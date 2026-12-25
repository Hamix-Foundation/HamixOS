use crate::splash::{Rgb, Shape};

pub const SIZE: i64 = 256;
pub const MAIN: Rgb = Rgb(0xf2, 0xf2, 0xee);
pub const FACET: Rgb = Rgb(0x9c, 0x9c, 0x94);

pub const SHAPES: [Shape; 12] = [
    Shape {
        facet: false,
        points: &[(31, 18), (82, 18), (225, 238), (174, 238)],
    },
    Shape {
        facet: false,
        points: &[(174, 18), (225, 18), (82, 238), (31, 238)],
    },
    Shape {
        facet: false,
        points: &[(18, 72), (37, 72), (37, 184), (18, 184)],
    },
    Shape {
        facet: false,
        points: &[(219, 72), (238, 72), (238, 184), (219, 184)],
    },
    Shape {
        facet: false,
        points: &[(37, 120), (105, 120), (105, 136), (37, 136)],
    },
    Shape {
        facet: false,
        points: &[(151, 120), (219, 120), (219, 136), (151, 136)],
    },
    Shape {
        facet: true,
        points: &[(31, 18), (82, 18), (52, 50)],
    },
    Shape {
        facet: true,
        points: &[(31, 238), (82, 238), (52, 206)],
    },
    Shape {
        facet: true,
        points: &[(174, 238), (225, 238), (204, 206)],
    },
    Shape {
        facet: true,
        points: &[(18, 72), (32, 72), (18, 86)],
    },
    Shape {
        facet: true,
        points: &[(18, 184), (32, 184), (18, 170)],
    },
    Shape {
        facet: true,
        points: &[(238, 184), (224, 184), (238, 170)],
    },
];
