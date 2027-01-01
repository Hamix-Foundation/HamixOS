use microhx_boot::elf::{Elf, PT_GNU_RELRO, PT_LOAD, PT_TLS, rela};

const HEADERS: usize = 4096;

fn parse(data: &[u8]) {
    let Ok(elf) = Elf::parse_headers(data, 1 << 24) else {
        return;
    };
    for segment in elf.program_headers().take(4096) {
        let _ = (segment.writable(), segment.executable());
        if segment.kind == PT_LOAD {
            let _ = segment.end();
        }
    }
    let _ = (elf.find(PT_TLS), elf.find(PT_GNU_RELRO));
    let base = elf.loads().map(|s| s.vaddr).min().unwrap_or(0);
    if let Ok(table) = elf.relocation_table(data, base) {
        for entry in data.get(table).unwrap_or_default().as_chunks().0 {
            let _ = rela(entry);
        }
    }
    let _ = elf.bytes(elf.entry, 16);
}

#[test]
fn damaged_program_headers_are_refused_without_panic() {
    let program = std::fs::read(std::env::current_exe().unwrap()).unwrap();
    hxfuzz::run("elf", &[&program[..HEADERS.min(program.len())]], parse);
}
