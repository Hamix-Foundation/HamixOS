use hxfs_volume::{BLOCK, Disk, DiskError};
use hxinstall_plan::{Area, DiskState, Editor, FoundDisk, Layout, MEBIBYTE, Needs, PlanError, arrange};
use hxparts::{Kind, Range, Scheme, Table};

const NEEDS: Needs = Needs {
    boot: 40 * MEBIBYTE,
    system: 200 * MEBIBYTE,
};
const DISK: u64 = 4096;

struct Blank;

impl Disk for Blank {
    fn blocks(&self) -> u64 {
        (DISK << 20) / BLOCK as u64
    }

    fn read(&mut self, _: u64, out: &mut [u8]) -> Result<(), DiskError> {
        out.fill(0);
        Ok(())
    }

    fn write(&mut self, _: u64, _: &[u8]) -> Result<(), DiskError> {
        Ok(())
    }

    fn flush(&mut self) -> Result<(), DiskError> {
        Ok(())
    }
}

const fn mebibytes(start: u64, length: u64) -> Range {
    Range {
        start: start * MEBIBYTE,
        sectors: length * MEBIBYTE,
    }
}

fn shared(scheme: Scheme) -> (Table, Editor) {
    let mut table = Table::empty(scheme, &Blank, [1; 16]).unwrap();
    table.add(Kind::Boot, mebibytes(1, 99), [2; 16]).unwrap();
    table.add(Kind::Swap, mebibytes(100, 1900), [3; 16]).unwrap();
    let editor = Editor::new(&disk(DiskState::Labelled(scheme), Some(&table)), NEEDS);
    (table, editor)
}

fn disk(state: DiskState, table: Option<&Table>) -> FoundDisk {
    FoundDisk {
        number: 0,
        sectors: DISK * MEBIBYTE,
        state,
        sketch: table.map(Table::sketch),
    }
}

fn free(editor: &Editor) -> Range {
    let areas = editor.areas();
    let mut free = areas.iter().filter(|area| matches!(area, Area::Free(_)));
    free.next_back().unwrap().range()
}

fn arranged(editor: &Editor, table: Option<Table>) -> Result<(), PlanError> {
    arrange(&editor.layout(), table, &Blank, &NEEDS, || [9; 16]).map(drop)
}

#[test]
fn free_space_becomes_a_system_beside_the_others() {
    for scheme in [Scheme::Classic, Scheme::Guid] {
        let (table, mut editor) = shared(scheme);
        assert_eq!(
            arranged(&editor, Some(table.clone())),
            Err(PlanError::Missing(Kind::Boot))
        );
        let room = free(&editor).sectors;
        match scheme {
            Scheme::Guid => editor.fill().unwrap(),
            Scheme::Classic => {
                assert!(editor.fill().is_err());
                assert_eq!(free(&editor).sectors, room);
                editor.create(Kind::Boot, free(&editor), NEEDS.boot).unwrap();
                let rest = free(&editor);
                editor.create(Kind::Volume, rest, rest.sectors).unwrap();
            }
        }
        assert_eq!(
            (editor.lost(), editor.areas().len()),
            (0, if scheme == Scheme::Guid { 5 } else { 4 })
        );
        arranged(&editor, Some(table)).unwrap();
    }
}

#[test]
fn a_deleted_partition_makes_room_and_is_counted() {
    let (table, mut editor) = shared(Scheme::Guid);
    editor.delete(2).unwrap();
    assert_eq!((editor.lost(), free(&editor)), (1, mebibytes(100, 3995)));
    editor.fill().unwrap();
    let Layout::Manual { removed, created, .. } = editor.layout() else {
        panic!("a manual layout");
    };
    assert_eq!((removed, created.len()), (vec![2], 3));
    arranged(&editor, Some(table.clone())).unwrap();
    editor.delete(2).unwrap();
    assert_eq!(editor.lost(), 1);
    editor.reset();
    assert!(!editor.is_changed() && editor.areas().len() == 3);
    arranged(&editor, Some(table)).unwrap_err();
}

#[test]
fn a_new_table_starts_over() {
    let (table, mut editor) = shared(Scheme::Classic);
    editor.start_over(Scheme::Guid).unwrap();
    assert_eq!((editor.lost(), editor.areas().len()), (2, 1));
    editor.fill().unwrap();
    arranged(&editor, Some(table)).unwrap();
    let mut editor = Editor::new(&disk(DiskState::Empty, None), NEEDS);
    assert!(!editor.has_table() && editor.areas().is_empty());
    assert_eq!(
        editor.create(Kind::Boot, mebibytes(1, 99), NEEDS.boot),
        Err(PlanError::NoTable)
    );
    editor.start_over(Scheme::Classic).unwrap();
    editor.fill().unwrap();
    arranged(&editor, None).unwrap();
}

#[test]
fn a_wrong_partition_is_refused_at_once() {
    let (_, mut editor) = shared(Scheme::Guid);
    let room = free(&editor);
    assert_eq!(
        editor.create(Kind::Boot, room, MEBIBYTE),
        Err(PlanError::TooSmall(Kind::Boot))
    );
    assert!(editor.create(Kind::Volume, room, room.sectors + MEBIBYTE).is_err());
    editor.create(Kind::Boot, room, NEEDS.boot).unwrap();
    assert_eq!(
        editor.create(Kind::Boot, free(&editor), NEEDS.boot),
        Err(PlanError::Twice(Kind::Boot))
    );
}
