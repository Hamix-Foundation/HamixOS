pub use microhx_boot::fdt::*;

pub fn parse_into(fdt: &Fdt<'static>, params: &mut super::BootParams) {
    fdt.walk(|n, parents| {
        if n.depth == 1 && (n.name == "memory" || n.name.starts_with("memory@")) {
            n.regs().for_each(|(b, s)| {
                if let Some(end) = b.checked_add(s) {
                    params.ram.add(super::Region::new(b, end));
                }
            });
        }
        if n.depth == 2 && parents.get(1) == Some(&"reserved-memory") {
            n.regs().for_each(|(b, s)| {
                if let Some(end) = b.checked_add(s) {
                    params.reserved.add_or_merge(super::Region::new(b, end));
                }
            });
        }
        if n.depth == 2
            && parents.get(1) == Some(&"cpus")
            && n.name.starts_with("cpu@")
            && n.is_enabled()
            && let Some((id, _)) = n.reg(0)
        {
            params.add_cpu(id);
        }
        true
    });
    for (addr, size) in fdt.reservations() {
        if let (Ok(start), Some(end)) = (usize::try_from(addr), addr.checked_add(size))
            && let Ok(end) = usize::try_from(end)
        {
            params.reserved.add_or_merge(super::Region::new(start, end));
        }
    }
    if let Some(chosen) = fdt.chosen() {
        if let Some(args) = chosen.prop("bootargs") {
            params.cmdline = args.str();
        }
        let start = chosen
            .prop("linux,initrd-start")
            .and_then(|p| p.cells(0, (p.value.len() / 4) as u32));
        let end = chosen
            .prop("linux,initrd-end")
            .and_then(|p| p.cells(0, (p.value.len() / 4) as u32));
        if let (Some(s), Some(e)) = (start, end)
            && e > s
        {
            params.initrd = Some(super::Region::new(s as usize, e as usize));
        }
    }
}
