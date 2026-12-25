use core::arch::asm;

use microhx_boot::LOW_LIMIT;

use crate::error::Error;
use crate::kernel::Kernel;
use crate::platform::{self, PAGE};

const TABLE_ENTRIES: usize = 512;
const DIRECTORIES: usize = 4;
const TABLES: usize = 2 + DIRECTORIES;
const LARGE_PAGE_SHIFT: u32 = 21;
const PRESENT_WRITABLE: u64 = 0b11;
const LARGE_PAGE: u64 = 1 << 7;
const FIVE_LEVELS: u64 = 1 << 12;

pub struct Relocation {
    from: u64,
    to: u64,
    bytes: usize,
    tables: u64,
}

fn overlaps((base, end): (u64, u64), (other, other_end): (u64, u64)) -> bool {
    base < other_end && other < end
}

fn has_five_levels() -> bool {
    let cr4: u64;
    unsafe { asm!("mov {}, cr4", out(reg) cr4, options(nomem, nostack, preserves_flags)) };
    cr4 & FIVE_LEVELS != 0
}

fn identity_tables() -> Result<u64, Error> {
    let base = platform::allocate_data(TABLES * PAGE, PAGE, Some(LOW_LIMIT))?;
    let entries = unsafe { core::slice::from_raw_parts_mut(base as *mut u64, TABLES * TABLE_ENTRIES) };
    entries.fill(0);
    let table = |index: usize| (base + (index * PAGE) as u64) | PRESENT_WRITABLE;
    entries[0] = table(1);
    for directory in 0..DIRECTORIES {
        entries[TABLE_ENTRIES + directory] = table(2 + directory);
    }
    for (page, entry) in entries[2 * TABLE_ENTRIES..].iter_mut().enumerate() {
        *entry = (page as u64) << LARGE_PAGE_SHIFT | LARGE_PAGE | PRESENT_WRITABLE;
    }
    Ok(base)
}

impl Relocation {
    pub fn prepare(kernel: &Kernel, in_use: &[(u64, u64)]) -> Result<Option<Self>, Error> {
        if kernel.loaded_at == kernel.base {
            return Ok(None);
        }
        let loader = platform::image_range()?;
        if has_five_levels() || loader.1 > LOW_LIMIT {
            return Err(Error::Kernel("the kernel cannot be moved into place"));
        }
        let tables = identity_tables()?;
        let target = (kernel.base, kernel.base + kernel.size as u64);
        let ours = [
            loader,
            (kernel.loaded_at, kernel.loaded_at + kernel.size as u64),
            (tables, tables + (TABLES * PAGE) as u64),
        ];
        if ours.iter().chain(in_use).any(|&range| overlaps(target, range)) {
            return Err(Error::Kernel("the loader occupies the memory of the kernel"));
        }
        Ok(Some(Self {
            from: kernel.loaded_at,
            to: kernel.base,
            bytes: kernel.size,
            tables,
        }))
    }

    pub fn jump(&self, entry: u64, block: u64) -> ! {
        unsafe {
            asm!(
                "cli",
                "cld",
                "mov cr3, {tables}",
                "rep movsb",
                "mov rdi, {block}",
                "jmp {entry}",
                tables = in(reg) self.tables,
                block = in(reg) block,
                entry = in(reg) entry,
                in("rsi") self.from,
                in("rdi") self.to,
                in("rcx") self.bytes,
                options(noreturn)
            )
        }
    }
}
