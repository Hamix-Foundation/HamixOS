use wayland_wire::{Args, WireError, Writer, header};

#[test]
fn messages_round_trip() {
    let mut out = Writer::default();
    drop(
        out.message(3, 1)
            .uint(7)
            .int(-2)
            .string("wl_shm")
            .array(&[1, 2, 3])
            .fixed(1.5),
    );
    let bytes = out.bytes();
    let h = header(bytes).unwrap().unwrap();
    assert_eq!((h.object, h.opcode, h.size), (3, 1, bytes.len()));
    assert_eq!(h.size % 4, 0);
    let mut args = Args::new(&bytes[8..h.size]);
    assert_eq!(args.uint(), Ok(7));
    assert_eq!(args.int(), Ok(-2));
    assert_eq!(args.string(), Ok(Some("wl_shm")));
    assert_eq!(args.array(), Ok(&[1u8, 2, 3][..]));
    assert_eq!(args.int(), Ok(384));
    assert_eq!(args.uint(), Err(WireError::Truncated));
}

#[test]
fn bad_input_is_an_error() {
    assert_eq!(header(&[1, 0, 0, 0]), Ok(None));
    let mut small = Vec::new();
    small.extend_from_slice(&1u32.to_ne_bytes());
    small.extend_from_slice(&(4u32 << 16).to_ne_bytes());
    assert_eq!(header(&small), Err(WireError::BadSize));
    let unterminated = [3u32.to_ne_bytes(), *b"abc\x01"].concat();
    assert_eq!(Args::new(&unterminated).string(), Err(WireError::BadString));
    let long = [100u32.to_ne_bytes(), *b"abcd"].concat();
    assert_eq!(Args::new(&long).array(), Err(WireError::Truncated));
    assert_eq!(Args::new(&0u32.to_ne_bytes()).string(), Ok(None));
    assert_eq!(Args::new(&0u32.to_ne_bytes()).new_id(), Err(WireError::NullObject));
}
