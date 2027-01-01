const ZLIB: &[u8] = &[
    0x78, 0xda, 0xcb, 0x48, 0xcd, 0xc9, 0xc9, 0x57, 0xc8, 0x40, 0x27, 0x01, 0x68, 0x03, 0x08, 0xb1,
];
const STORED: &[u8] = &[0x01, 0x03, 0x00, 0xfc, 0xff, b'a', b'b', b'c'];
const PNG: &[u8] = include_bytes!("../../image/samples/small-rgba.png");

const LIMIT: usize = 1 << 20;

#[test]
fn damaged_streams_are_refused_without_panic() {
    hxfuzz::run("inflate", &[ZLIB, &ZLIB[2..], STORED, &PNG[41..]], |data| {
        let _ = hxinflate::inflate(data, LIMIT);
        let _ = hxinflate::zlib(data, LIMIT);
        let _ = hxinflate::gzip(data, LIMIT);
    });
}
