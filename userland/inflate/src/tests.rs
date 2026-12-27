use crate::{InflateError, adler32, crc32, gzip, inflate, zlib};

const HELLO: &[u8] = &[
    0x78, 0xda, 0xcb, 0x48, 0xcd, 0xc9, 0xc9, 0x57, 0xc8, 0x40, 0x27, 0x01, 0x68, 0x03, 0x08, 0xb1,
];

#[test]
fn checksums_match_known_values() {
    assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
    assert_eq!(adler32(b"Wikipedia"), 0x11e6_0398);
}

#[test]
fn expands_repeated_text() {
    assert_eq!(zlib(HELLO, 1024).unwrap(), b"hello hello hello hello");
}

#[test]
fn refuses_output_over_the_limit() {
    assert_eq!(inflate(&HELLO[2..], 4), Err(InflateError::TooLarge));
}

#[test]
fn cut_input_is_an_error() {
    for end in 0..HELLO.len() {
        assert!(zlib(&HELLO[..end], 1024).is_err());
    }
    assert_eq!(gzip(b"\x1f\x8b", 10), Err(InflateError::Truncated));
}
