use crate::css::ListStyle;

const ROMAN: [(i32, &str); 13] = [
    (1000, "m"),
    (900, "cm"),
    (500, "d"),
    (400, "cd"),
    (100, "c"),
    (90, "xc"),
    (50, "l"),
    (40, "xl"),
    (10, "x"),
    (9, "ix"),
    (5, "v"),
    (4, "iv"),
    (1, "i"),
];

fn alphabetic(mut value: i32) -> String {
    let mut letters = Vec::new();
    while value > 0 {
        value -= 1;
        letters.push(char::from(b'a' + (value % 26) as u8));
        value /= 26;
    }
    letters.iter().rev().collect()
}

fn roman(mut value: i32) -> String {
    let mut out = String::new();
    for (worth, letters) in ROMAN {
        while value >= worth {
            out.push_str(letters);
            value -= worth;
        }
    }
    out
}

pub fn numbered(style: ListStyle, value: i32) -> String {
    let in_letters = (1..4000).contains(&value);
    match style {
        ListStyle::None => String::new(),
        ListStyle::Disc => "•".into(),
        ListStyle::Circle => "◦".into(),
        ListStyle::Square => "▪".into(),
        ListStyle::LeadingZero => format!("{value:02}"),
        ListStyle::LowerAlpha | ListStyle::LowerLatin if in_letters => alphabetic(value),
        ListStyle::UpperAlpha | ListStyle::UpperLatin if in_letters => alphabetic(value).to_uppercase(),
        ListStyle::LowerRoman if in_letters => roman(value),
        ListStyle::UpperRoman if in_letters => roman(value).to_uppercase(),
        _ => value.to_string(),
    }
}
