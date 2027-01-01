use wayland_wire::{Args, Writer, header};

#[test]
fn damaged_messages_are_refused_without_panic() {
    let mut writer = Writer::default();
    writer
        .message(3, 1)
        .uint(7)
        .int(-7)
        .string("wl_compositor")
        .array(&[1, 2, 3])
        .uint(0);
    let message = writer.bytes().to_vec();
    hxfuzz::run("wayland-wire", &[&message], |data| {
        let mut rest = data;
        while let Ok(Some(found)) = header(rest) {
            let Some(body) = rest.get(8..found.size) else {
                break;
            };
            let mut args = Args::new(body);
            let _ = (
                args.uint(),
                args.int(),
                args.string(),
                args.array(),
                args.object(),
                args.new_id(),
            );
            let mut again = Args::new(body);
            while again.string().is_ok() {}
            rest = &rest[found.size..];
        }
    });
}
