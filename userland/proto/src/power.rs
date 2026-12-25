crate::protocol! {
    name "hxpower";
    version (1, 0);
    errors {
        Unsupported = 1,
    }
    messages {
        16 power_off() -> ();
        17 reset() -> ();
    }
}
