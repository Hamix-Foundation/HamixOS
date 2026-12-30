use hxdraw::Color;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Theme {
    pub is_dark: bool,
    pub strip: Color,
    pub bar: Color,
    pub view: Color,
    pub popover: Color,
    pub text: Color,
    pub muted: Color,
    pub disabled: Color,
    pub line: Color,
    pub edge: Color,
    pub hover: Color,
    pub pressed: Color,
    pub accent: Color,
    pub accent_text: Color,
    pub selection: Color,
    pub danger: Color,
    pub veil: Color,
}

pub const ACCENTS: [(&str, u32); 5] = [
    ("Graphite", 0xff8e_95a0),
    ("Blue", 0xff5b_9af0),
    ("Violet", 0xffa4_7fe0),
    ("Amber", 0xffe0_a040),
    ("Green", 0xff5c_c08a),
];

const SELECTION_ALPHA: u32 = 0x66;

pub const fn glass(alpha: u32, color: u32) -> Color {
    const fn part(alpha: u32, color: u32, shift: u32) -> u32 {
        ((((color >> shift) & 0xff) * alpha + 127) / 255) << shift
    }
    Color(alpha << 24 | part(alpha, color, 16) | part(alpha, color, 8) | part(alpha, color, 0))
}

const DARK: Theme = Theme {
    is_dark: true,
    strip: Color(0xff25_2523),
    bar: Color(0xff2e_2e2c),
    view: Color(0xff25_2523),
    popover: Color(0xff36_3634),
    text: Color(0xfff2_f2ee),
    muted: Color(0xffb4_b4ad),
    disabled: Color(0xff72_726e),
    line: Color(0xff1c_1c1a),
    edge: Color(0xff55_5551),
    hover: glass(0x16, 0xff_ffff),
    pressed: glass(0x26, 0xff_ffff),
    accent: Color(ACCENTS[0].1),
    accent_text: Color(0xff1e_1e1c),
    selection: glass(SELECTION_ALPHA, ACCENTS[0].1),
    danger: Color(0xffc4_4a40),
    veil: glass(0x80, 0),
};

const LIGHT: Theme = Theme {
    is_dark: false,
    strip: Color(0xffcf_cfcb),
    bar: Color(0xffe6_e6e3),
    view: Color(0xfff8_f8f6),
    popover: Color(0xfff4_f4f2),
    text: Color(0xff20_201e),
    muted: Color(0xff55_5550),
    disabled: Color(0xff98_9893),
    line: Color(0xffb0_b0ab),
    edge: Color(0xff9d_9d98),
    hover: glass(0x12, 0),
    pressed: glass(0x22, 0),
    accent: Color(ACCENTS[0].1),
    accent_text: Color(0xffff_ffff),
    selection: glass(SELECTION_ALPHA, ACCENTS[0].1),
    danger: Color(0xffb0_3a32),
    veil: glass(0x50, 0),
};

impl Theme {
    pub const DARK: Self = DARK;
    pub const LIGHT: Self = LIGHT;

    #[must_use]
    pub fn with_accent(self, accent: Color) -> Self {
        Self {
            accent,
            selection: glass(SELECTION_ALPHA, accent.0),
            ..self
        }
    }

    pub fn new(is_dark: bool, accent: usize) -> Self {
        let (_, accent) = ACCENTS.get(accent).copied().unwrap_or(ACCENTS[0]);
        if is_dark { DARK } else { LIGHT }.with_accent(Color(accent))
    }
}
