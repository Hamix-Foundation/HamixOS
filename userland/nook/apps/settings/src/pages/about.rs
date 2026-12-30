use nook_ui::session::processor_name;
use nook_ui::{NodeId, Spec, Ui, icons};

const ARCHITECTURE: &str = match (cfg!(target_arch = "x86_64"), cfg!(target_arch = "aarch64")) {
    (true, _) => "x86_64",
    (_, true) => "aarch64",
    _ => "riscv64",
};

const UNKNOWN: &str = "Unknown";
const DESKTOP: &str = "Nook";

pub fn build(ui: &mut Ui, page: NodeId, screen: (u32, u32)) {
    let head = ui.add(page, Spec::new("box").class("about-head"));
    ui.add(head, Spec::image(&icons::LOGO));
    ui.add(head, Spec::label("HamixOS").class("product"));
    ui.add(
        head,
        Spec::label(concat!("Version ", env!("CARGO_PKG_VERSION"))).class("hint"),
    );
    let rows = ui.add(page, Spec::new("box").class("rows"));
    let processor = processor_name().unwrap_or_else(|| UNKNOWN.into());
    let cores = alloc::format!("{}", hxrt::space::cpus());
    let display = alloc::format!("{} × {}", screen.0, screen.1);
    for (name, value) in [
        ("Kernel", "MicroHX"),
        ("Architecture", ARCHITECTURE),
        ("Processor", processor.as_str()),
        ("Processor cores", cores.as_str()),
        ("Display", display.as_str()),
        ("Desktop", DESKTOP),
    ] {
        let row = ui.add(rows, Spec::new("box").class("list-row").row());
        ui.add(row, Spec::label(name).grow(1));
        let shown = Spec::label(value).class("value");
        ui.add(
            row,
            match value {
                DESKTOP => shown.icon(&icons::NOOK),
                _ => shown,
            },
        );
    }
}
