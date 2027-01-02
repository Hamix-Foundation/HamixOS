use hxfs_volume::{BLOCK, Disk, DiskError, Identity, Kind as NodeKind, Owner, ROOT, Time, Volume};
use hxinstall_plan::{
    DiskState, FoundDisk, Layout, Listing, MEBIBYTE, Needs, NewPart, Ownership, Person, Plan, PlanError, Planter,
    arrange,
};
use hxparts::{Kind, PartError, Range, Scheme, Table};

const NEEDS: Needs = Needs {
    boot: 40 * MEBIBYTE,
    system: 100 * MEBIBYTE,
};

struct Memory(Vec<u8>);

impl Memory {
    fn mebibytes(count: usize) -> Self {
        Self(vec![0; count << 20])
    }
}

impl Disk for Memory {
    fn blocks(&self) -> u64 {
        (self.0.len() / BLOCK) as u64
    }

    fn read(&mut self, first: u64, out: &mut [u8]) -> Result<(), DiskError> {
        let at = first as usize * BLOCK;
        out.copy_from_slice(self.0.get(at..at + out.len()).ok_or(DiskError::OutOfRange)?);
        Ok(())
    }

    fn write(&mut self, first: u64, data: &[u8]) -> Result<(), DiskError> {
        let at = first as usize * BLOCK;
        let place = self.0.get_mut(at..at + data.len()).ok_or(DiskError::OutOfRange)?;
        place.copy_from_slice(data);
        Ok(())
    }

    fn flush(&mut self) -> Result<(), DiskError> {
        Ok(())
    }
}

const fn part(kind: Kind, start: u64, length: u64) -> NewPart {
    NewPart {
        kind,
        range: Range {
            start: start * MEBIBYTE,
            sectors: length * MEBIBYTE,
        },
    }
}

fn manual(label: Option<Scheme>, removed: &[u32], created: &[NewPart]) -> Layout {
    Layout::Manual {
        label,
        removed: removed.to_vec(),
        created: created.to_vec(),
    }
}

fn plan(layout: Layout) -> Plan {
    Plan {
        disk: 1,
        layout,
        host: "hamixos".into(),
        person: Person {
            name: "oleh".into(),
            password: "a secret with spaces".into(),
        },
        disk_password: Some("disk secret 9".into()),
    }
}

#[test]
fn a_plan_survives_its_text() {
    let created = [part(Kind::Boot, 16, 40), part(Kind::Volume, 56, 200)];
    for layout in [
        Layout::Whole { swap: 512 },
        manual(Some(Scheme::Guid), &[], &created),
        manual(None, &[3, 1], &created),
    ] {
        let plan = plan(layout);
        assert_eq!(Plan::parse(&plan.render()), Ok(plan.clone()));
        plan.check().unwrap();
    }
}

#[test]
fn a_cut_or_strange_plan_is_refused() {
    let text = plan(Layout::Whole { swap: 0 }).render();
    for end in 0..text.len() - 1 {
        assert!(Plan::parse(&text[..end]).is_err(), "{end}");
    }
    for bad in ["format everything\n", "remove 1\n", "whole -1\n", "disk x\n"] {
        assert!(Plan::parse(&format!("{bad}{text}")).is_err());
    }
}

#[test]
fn a_plan_checks_its_people() {
    let with = |change: fn(&mut Plan)| {
        let mut plan = plan(Layout::Whole { swap: 0 });
        change(&mut plan);
        plan.check()
    };
    assert_eq!(with(|plan| plan.person.name = "Oleh".into()), Err(PlanError::Name));
    assert_eq!(
        with(|plan| plan.person.password = "short".into()),
        Err(PlanError::ShortPassword)
    );
    assert_eq!(with(|plan| plan.host = "-x".into()), Err(PlanError::Host));
    assert_eq!(
        with(|plan| plan.disk_password = Some("пароль диска".into())),
        Err(PlanError::DiskPassword)
    );
}

#[test]
fn a_listing_survives_its_text() {
    let disk = Memory::mebibytes(64);
    let mut table = Table::empty(Scheme::Guid, &disk, [1; 16]).unwrap();
    let windows = part(Kind::Volume, 1, 8);
    table.add(windows.kind, windows.range, [2; 16]).unwrap();
    let listing = Listing {
        boot_least: 81_920,
        system_least: 900_000,
        disks: vec![
            FoundDisk {
                number: 0,
                sectors: 131_072,
                state: DiskState::Labelled(Scheme::Guid),
                sketch: Some(table.sketch()),
            },
            FoundDisk {
                number: 1,
                sectors: 8,
                state: DiskState::Medium,
                sketch: None,
            },
        ],
    };
    let text = listing.render();
    assert_eq!(Listing::parse(&text), Some(listing));
    assert_eq!(Listing::parse(&text[..text.len() - 4]), None);
}

#[test]
fn a_whole_disk_is_divided_without_gaps() {
    let disk = Memory::mebibytes(512);
    let found = arrange(&Layout::Whole { swap: 64 }, None, &disk, &NEEDS, || [5; 16]).unwrap();
    assert_eq!(found.boot, part(Kind::Boot, 16, 40).range);
    assert_eq!(found.system, part(Kind::Volume, 56, 392).range);
    assert_eq!(found.swap, Some(part(Kind::Swap, 448, 64).range));
    assert_eq!(found.table.parts().len(), 3);
    let small = Memory::mebibytes(128);
    let refused = arrange(&Layout::Whole { swap: 0 }, None, &small, &NEEDS, || [5; 16]);
    assert_eq!(refused.unwrap_err(), PlanError::DiskTooSmall);
}

fn shared_disk() -> (Memory, Table) {
    let disk = Memory::mebibytes(512);
    let mut table = Table::empty(Scheme::Guid, &disk, [1; 16]).unwrap();
    for (kind, start, length) in [(Kind::Boot, 1, 99), (Kind::Volume, 100, 100), (Kind::Swap, 200, 100)] {
        let part = part(kind, start, length);
        table.add(part.kind, part.range, [2; 16]).unwrap();
    }
    (disk, table)
}

#[test]
fn a_manual_plan_leaves_the_other_parts_alone() {
    let (disk, table) = shared_disk();
    let created = [part(Kind::Boot, 200, 40), part(Kind::Volume, 240, 200)];
    let layout = manual(None, &[3], &created);
    let found = arrange(&layout, Some(table.clone()), &disk, &NEEDS, || [6; 16]).unwrap();
    assert_eq!(found.table.parts()[..2], table.parts()[..2]);
    assert_eq!((found.boot, found.system), (created[0].range, created[1].range));
    assert!(!found.is_whole);
}

#[test]
fn a_manual_plan_names_its_mistake() {
    let (disk, table) = shared_disk();
    let boot = part(Kind::Boot, 300, 40);
    let system = part(Kind::Volume, 340, 120);
    let refused = |removed: &[u32], created: &[NewPart]| {
        let layout = manual(None, removed, created);
        arrange(&layout, Some(table.clone()), &disk, &NEEDS, || [6; 16]).unwrap_err()
    };
    assert_eq!(refused(&[], &[system]), PlanError::Missing(Kind::Boot));
    assert_eq!(refused(&[], &[boot]), PlanError::Missing(Kind::Volume));
    assert_eq!(refused(&[], &[boot, boot, system]), PlanError::Twice(Kind::Boot));
    assert_eq!(refused(&[9], &[boot, system]), PlanError::Part(PartError::NotFound));
    let taken = part(Kind::Volume, 150, 120);
    assert_eq!(refused(&[], &[boot, taken]), PlanError::Part(PartError::Occupied));
    let small = part(Kind::Volume, 340, 10);
    assert_eq!(refused(&[], &[boot, small]), PlanError::TooSmall(Kind::Volume));
    let without_table = arrange(&manual(None, &[], &[boot, system]), None, &disk, &NEEDS, || [6; 16]);
    assert_eq!(without_table.unwrap_err(), PlanError::NoTable);
}

#[test]
fn a_planted_volume_mounts_with_everything() {
    let identity = Identity {
        uuid: [1; 16],
        hash_key: [2; 16],
        label: [0; 32],
    };
    let now = Time { seconds: 1, nanos: 0 };
    let mut planter = Planter::new(Volume::format(Memory::mebibytes(32), identity, now).unwrap());
    let owned = |mode, uid| Ownership { mode, uid, gid: uid };
    planter.directory("system", owned(0o755, 0)).unwrap();
    planter.directory("system/bin", owned(0o700, 0)).unwrap();
    planter.directory("system/bin", owned(0o755, 0)).unwrap();
    let first = planter.file("system/bin/a", owned(0o4750, 0), Some((1, 9))).unwrap();
    let data: Vec<u8> = (0..300_000_u32).map(|i| (i % 251) as u8).collect();
    planter.write(first.node, 0, &data).unwrap();
    let second = planter.file("system/b", owned(0o4750, 0), Some((1, 9))).unwrap();
    assert!(second.is_linked && second.node == first.node);
    planter.symlink("link", b"system/b", owned(0o777, 0)).unwrap();
    planter.whole_file("note", owned(0o600, 1000), b"text").unwrap();
    assert!(planter.file("missing/x", owned(0o600, 0), None).is_err());

    let mut volume = Volume::mount(planter.finish().unwrap()).unwrap();
    let system = volume.lookup(ROOT, b"system").unwrap();
    let node = volume.lookup(system, b"b").unwrap();
    let inode = volume.inode(node).unwrap();
    assert_eq!((inode.size, inode.mode, inode.kind), (300_000, 0o4750, NodeKind::File));
    let mut read = vec![0; 300_000];
    volume.read(node, 0, &mut read).unwrap();
    assert!(read == data);
    let note = volume.lookup(ROOT, b"note").unwrap();
    assert_eq!(volume.inode(note).unwrap().owner, Owner { uid: 1000, gid: 1000 });
}
