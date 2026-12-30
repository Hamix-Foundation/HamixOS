use hxdraw::{Path, Transform};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Back,
    Forward,
    Reload,
    Close,
    Plus,
    Minimize,
    Maximize,
    Restore,
    Dots,
    Star,
    StarFilled,
    Lock,
    Warning,
    Search,
    Check,
    More,
    Up,
    Down,
    Folder,
    File,
    Page,
    Clock,
    Home,
    Desktop,
    Download,
    Music,
    Picture,
    Film,
    Disk,
}

pub const GRID: f32 = 16.0;
const STROKE: f32 = 1.4;

fn lines(path: &mut Path, points: &[(f32, f32)], is_closed: bool) {
    for (index, (x, y)) in points.iter().enumerate() {
        match index {
            0 => path.move_to(*x, *y),
            _ => path.line_to(*x, *y),
        }
    }
    if is_closed {
        path.close();
    }
}

fn star() -> [(f32, f32); 10] {
    const INNER: f32 = 0.42;
    const RADIUS: f32 = 6.6;
    std::array::from_fn(|index| {
        let turn = index as f32 * std::f32::consts::PI / 5.0 - std::f32::consts::FRAC_PI_2;
        let radius = if index % 2 == 0 { RADIUS } else { RADIUS * INNER };
        (8.0 + radius * turn.cos(), 8.6 + radius * turn.sin())
    })
}

fn is_solid(icon: Icon) -> bool {
    matches!(icon, Icon::Dots | Icon::StarFilled)
}

fn outline(icon: Icon, transform: Transform) -> Path {
    let mut path = Path::new(transform);
    let p = &mut path;
    match icon {
        Icon::Back => {
            lines(p, &[(8.0, 3.0), (3.0, 8.0), (8.0, 13.0)], false);
            lines(p, &[(3.0, 8.0), (13.0, 8.0)], false);
        }
        Icon::Forward => {
            lines(p, &[(8.0, 3.0), (13.0, 8.0), (8.0, 13.0)], false);
            lines(p, &[(3.0, 8.0), (13.0, 8.0)], false);
        }
        Icon::Reload => {
            p.move_to(12.6, 5.2);
            p.cubic_to(11.5, 3.6, 9.9, 2.8, 8.0, 2.8);
            p.cubic_to(5.1, 2.8, 2.8, 5.1, 2.8, 8.0);
            p.cubic_to(2.8, 10.9, 5.1, 13.2, 8.0, 13.2);
            p.cubic_to(10.3, 13.2, 12.3, 11.7, 13.0, 9.6);
            lines(p, &[(13.0, 2.4), (13.0, 5.6), (9.8, 5.6)], false);
        }
        Icon::Close => {
            lines(p, &[(4.0, 4.0), (12.0, 12.0)], false);
            lines(p, &[(12.0, 4.0), (4.0, 12.0)], false);
        }
        Icon::Plus => {
            lines(p, &[(8.0, 3.2), (8.0, 12.8)], false);
            lines(p, &[(3.2, 8.0), (12.8, 8.0)], false);
        }
        Icon::Minimize => lines(p, &[(3.8, 8.5), (12.2, 8.5)], false),
        Icon::Maximize => lines(p, &[(4.0, 4.0), (12.0, 4.0), (12.0, 12.0), (4.0, 12.0)], true),
        Icon::Restore => {
            lines(p, &[(3.6, 6.0), (10.0, 6.0), (10.0, 12.4), (3.6, 12.4)], true);
            lines(
                p,
                &[(6.0, 6.0), (6.0, 3.6), (12.4, 3.6), (12.4, 10.0), (10.0, 10.0)],
                false,
            );
        }
        Icon::Dots => [3.4, 8.0, 12.6].into_iter().for_each(|y| p.circle(8.0, y, 1.35)),
        Icon::Star | Icon::StarFilled => lines(p, &star(), true),
        Icon::Lock => {
            lines(p, &[(4.0, 7.4), (12.0, 7.4), (12.0, 13.0), (4.0, 13.0)], true);
            p.move_to(5.6, 7.4);
            p.line_to(5.6, 5.4);
            p.cubic_to(5.6, 2.2, 10.4, 2.2, 10.4, 5.4);
            p.line_to(10.4, 7.4);
        }
        Icon::Warning => {
            lines(p, &[(8.0, 2.8), (14.0, 13.0), (2.0, 13.0)], true);
            lines(p, &[(8.0, 6.6), (8.0, 9.4)], false);
            lines(p, &[(8.0, 11.0), (8.0, 11.6)], false);
        }
        Icon::Search => {
            p.circle(7.0, 7.0, 4.2);
            lines(p, &[(10.2, 10.2), (13.4, 13.4)], false);
        }
        Icon::Check => lines(p, &[(3.6, 8.4), (6.8, 11.6), (12.6, 4.8)], false),
        Icon::More => lines(p, &[(6.0, 4.0), (10.0, 8.0), (6.0, 12.0)], false),
        Icon::Up => lines(p, &[(4.0, 10.0), (8.0, 6.0), (12.0, 10.0)], false),
        Icon::Down => lines(p, &[(4.0, 6.0), (8.0, 10.0), (12.0, 6.0)], false),
        Icon::Folder => lines(
            p,
            &[
                (2.4, 4.0),
                (6.4, 4.0),
                (7.8, 5.6),
                (13.6, 5.6),
                (13.6, 12.6),
                (2.4, 12.6),
            ],
            true,
        ),
        Icon::File | Icon::Page => {
            lines(
                p,
                &[(4.0, 2.4), (9.4, 2.4), (12.2, 5.2), (12.2, 13.6), (4.0, 13.6)],
                true,
            );
            lines(p, &[(9.4, 2.4), (9.4, 5.2), (12.2, 5.2)], false);
        }
        Icon::Clock => {
            p.circle(8.0, 8.0, 5.6);
            lines(p, &[(8.0, 4.8), (8.0, 8.0), (10.4, 9.4)], false);
        }
        Icon::Home => {
            lines(p, &[(2.4, 8.2), (8.0, 3.0), (13.6, 8.2)], false);
            lines(p, &[(4.0, 7.2), (4.0, 13.0), (12.0, 13.0), (12.0, 7.2)], false);
        }
        Icon::Desktop => {
            lines(p, &[(2.4, 3.6), (13.6, 3.6), (13.6, 10.6), (2.4, 10.6)], true);
            lines(p, &[(5.4, 13.2), (10.6, 13.2)], false);
        }
        Icon::Download => {
            lines(p, &[(8.0, 2.8), (8.0, 10.0)], false);
            lines(p, &[(4.8, 7.0), (8.0, 10.2), (11.2, 7.0)], false);
            lines(p, &[(3.2, 13.2), (12.8, 13.2)], false);
        }
        Icon::Music => {
            p.circle(5.0, 12.0, 1.8);
            p.circle(11.4, 10.8, 1.8);
            lines(p, &[(6.8, 12.0), (6.8, 4.0), (13.2, 2.8), (13.2, 10.8)], false);
        }
        Icon::Picture => {
            lines(p, &[(2.4, 3.4), (13.6, 3.4), (13.6, 12.6), (2.4, 12.6)], true);
            lines(
                p,
                &[(2.8, 11.4), (6.4, 7.6), (9.0, 10.2), (10.6, 8.6), (13.2, 11.2)],
                false,
            );
        }
        Icon::Film => {
            lines(p, &[(2.4, 3.6), (13.6, 3.6), (13.6, 12.4), (2.4, 12.4)], true);
            lines(p, &[(6.6, 6.0), (10.2, 8.0), (6.6, 10.0)], true);
        }
        Icon::Disk => {
            lines(p, &[(2.4, 5.0), (13.6, 5.0), (13.6, 11.6), (2.4, 11.6)], true);
            lines(p, &[(10.4, 8.4), (11.4, 8.4)], false);
        }
    }
    path
}

pub fn shape(icon: Icon, transform: Transform) -> Path {
    let outline = outline(icon, transform);
    match is_solid(icon) {
        true => outline,
        false => outline.stroke(STROKE * transform.scale_x),
    }
}

pub const LOGO_GRID: f32 = 256.0;

pub fn logo(transform: Transform) -> [Path; 2] {
    let shape = |outlines: &[&[(f32, f32)]]| {
        let mut path = Path::new(transform);
        for outline in outlines {
            lines(&mut path, outline, true);
        }
        path
    };
    let tile = [
        (66.0, 14.0),
        (190.0, 14.0),
        (242.0, 66.0),
        (242.0, 190.0),
        (190.0, 242.0),
        (66.0, 242.0),
        (14.0, 190.0),
        (14.0, 66.0),
    ];
    let needle = [(194.0, 62.0), (104.0, 104.0), (62.0, 194.0), (152.0, 152.0)];
    let facets = [
        [(190.0, 14.0), (242.0, 14.0), (242.0, 66.0)],
        [(14.0, 190.0), (14.0, 242.0), (66.0, 242.0)],
        [(62.0, 194.0), (104.0, 104.0), (152.0, 152.0)],
    ];
    [shape(&[&tile, &needle]), shape(&[&facets[0], &facets[1], &facets[2]])]
}
