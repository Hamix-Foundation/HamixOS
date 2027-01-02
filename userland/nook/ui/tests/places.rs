use nook_ui::places::{Cell, Grid, Places, neighbour};

const GRID: Grid = Grid { columns: 4, rows: 3 };

fn at(column: u32, row: u32) -> Cell {
    Cell::new(column, row)
}

#[test]
fn new_icons_fill_columns_from_the_top() {
    let cells = GRID.settle(&["a", "b", "c", "d"], &Places::default());
    assert_eq!(cells, [at(0, 0), at(0, 1), at(0, 2), at(1, 0)]);
}

#[test]
fn remembered_icons_stay_and_others_go_around() {
    let places = Places::parse("0 0 c\n3 2 b\n9 9 d\n0 0 e\n");
    let cells = GRID.settle(&["a", "b", "c", "d", "e"], &places);
    assert_eq!(cells, [at(0, 1), at(3, 2), at(0, 0), at(0, 2), at(1, 0)]);
}

#[test]
fn more_icons_than_cells_all_get_a_place() {
    let names = ["x"; 20];
    let mut cells = GRID.settle(&names, &Places::default());
    cells.dedup();
    assert_eq!(cells.len(), names.len());
}

#[test]
fn a_moved_icon_never_covers_another() {
    let cells = [at(0, 0), at(0, 1), at(1, 0)];
    assert_eq!(GRID.moved(&cells, &[0], (2, 1))[0], at(2, 1));
    let pushed = GRID.moved(&cells, &[0], (1, 0));
    assert_eq!(pushed[1..], cells[1..]);
    assert!(!cells[1..].contains(&pushed[0]));
}

#[test]
fn a_group_keeps_its_shape_at_the_edge() {
    let cells = [at(1, 1), at(2, 1), at(0, 0)];
    assert_eq!(GRID.moved(&cells, &[0, 1], (9, 9)), [at(2, 2), at(3, 2), at(0, 0)]);
    assert_eq!(GRID.moved(&cells, &[0, 1], (-9, 0))[..2], [at(0, 1), at(1, 1)]);
}

#[test]
fn a_full_grid_leaves_icons_where_they_are() {
    let grid = Grid { columns: 1, rows: 2 };
    let cells = [at(0, 0), at(0, 1)];
    assert_eq!(grid.moved(&cells, &[0], (0, 1)), cells);
}

#[test]
fn places_survive_saving() {
    let mut places = Places::default();
    places.put("New Folder 2", at(1, 2));
    places.put("bad\nname", at(0, 0));
    places.put("b", at(3, 0));
    places.rename("b", "c");
    let read = Places::parse(&places.text());
    assert_eq!(read.of("New Folder 2"), Some(at(1, 2)));
    assert_eq!((read.of("b"), read.of("c")), (None, Some(at(3, 0))));
    assert_eq!(read.of("bad"), None);
    assert!(Places::parse("x y z\n1\n\n-1 2 a\n1 2 \n").is_empty());
}

#[test]
fn arrows_find_the_next_icon() {
    let cells = [at(0, 0), at(0, 2), at(2, 0), at(3, 2)];
    assert_eq!(neighbour(&cells, 0, (0, 1)), Some(1));
    assert_eq!(neighbour(&cells, 0, (1, 0)), Some(2));
    assert_eq!(neighbour(&cells, 1, (1, 0)), Some(3));
    assert_eq!(neighbour(&cells, 0, (-1, 0)), None);
    assert_eq!(neighbour(&cells, 9, (1, 0)), None);
}
