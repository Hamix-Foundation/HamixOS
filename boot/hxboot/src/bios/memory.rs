use microhx_boot::{LOW_LIMIT, MemoryRegion, kind};

use crate::error::Error;
use crate::global::Global;
use crate::platform::{PAGE, pages_for};
use crate::rm::{self, CARRY, Regs};

const MAX_E820: usize = 128;
const MAX_ALLOCATIONS: usize = 64;
const LOW_END: u64 = 1 << 20;
const SMAP: u32 = 0x534d_4150;

#[derive(Clone, Copy, Default)]
struct Range {
    base: u64,
    end: u64,
    kind: u32,
}

struct State {
    map: [Range; MAX_E820],
    count: usize,
    used: [Range; MAX_ALLOCATIONS],
    used_count: usize,
}

static STATE: Global<State> = Global::new(State {
    map: [Range {
        base: 0,
        end: 0,
        kind: 0,
    }; MAX_E820],
    count: 0,
    used: [Range {
        base: 0,
        end: 0,
        kind: 0,
    }; MAX_ALLOCATIONS],
    used_count: 0,
});

#[repr(C, align(8))]
struct E820Entry {
    base: u64,
    len: u64,
    kind: u32,
    attr: u32,
}

#[unsafe(link_section = ".lowdata")]
static mut E820_BUF: E820Entry = E820Entry {
    base: 0,
    len: 0,
    kind: 0,
    attr: 0,
};

fn state() -> &'static mut State {
    STATE.get()
}

pub fn init() -> Result<usize, Error> {
    let st = state();
    let buf = &raw mut E820_BUF;
    let (segment, offset) = rm::segment(buf as usize);
    let mut cont = 0;
    loop {
        unsafe {
            buf.write_volatile(E820Entry {
                base: 0,
                len: 0,
                kind: 0,
                attr: 1,
            })
        };
        let mut r = Regs {
            eax: 0xe820,
            ebx: cont,
            ecx: 24,
            edx: SMAP,
            edi: u32::from(offset),
            es: segment,
            ..Regs::default()
        };
        rm::int(0x15, &mut r);
        if r.eflags & CARRY != 0 || r.eax != SMAP {
            break;
        }
        let e = unsafe { buf.read_volatile() };
        let ignored = r.ecx >= 24 && e.attr & 1 == 0;
        if e.len != 0 && !ignored && st.count < MAX_E820 {
            st.map[st.count] = Range {
                base: e.base,
                end: e.base.saturating_add(e.len),
                kind: e.kind,
            };
            st.count += 1;
        }
        cont = r.ebx;
        if cont == 0 {
            break;
        }
    }
    if st.count == 0 {
        return Err(Error::Missing("the E820 memory map"));
    }
    Ok(st.count)
}

pub fn regions() -> impl Iterator<Item = MemoryRegion> {
    let st = state();
    st.map[..st.count].iter().map(|r| MemoryRegion {
        base: r.base,
        size: r.end - r.base,
        kind: match r.kind {
            1 => kind::USABLE,
            3 => kind::ACPI_RECLAIMABLE,
            4 => kind::ACPI_NVS,
            5 => kind::BAD,
            _ => kind::RESERVED,
        },
        reserved: 0,
    })
}

pub fn count() -> usize {
    state().count
}

fn overlaps(a: &Range, base: u64, end: u64) -> bool {
    a.base < end && base < a.end
}

fn free_range(base: u64, end: u64) -> bool {
    let st = state();
    base >= LOW_END
        && end <= LOW_LIMIT
        && st.map[..st.count]
            .iter()
            .any(|r| r.kind == 1 && r.base <= base && end <= r.end)
        && !st.map[..st.count].iter().any(|r| r.kind != 1 && overlaps(r, base, end))
        && !st.used[..st.used_count].iter().any(|r| overlaps(r, base, end))
}

fn record(base: u64, end: u64) -> Result<u64, Error> {
    let st = state();
    if st.used_count == MAX_ALLOCATIONS {
        return Err(Error::Kernel("too many hxboot allocations"));
    }
    st.used[st.used_count] = Range { base, end, kind: 1 };
    st.used_count += 1;
    Ok(base)
}

fn round(bytes: usize) -> u64 {
    (pages_for(bytes.max(1)) * PAGE) as u64
}

pub fn allocate_image(address: u64, bytes: usize) -> Result<u64, Error> {
    let end = address
        .checked_add(round(bytes))
        .ok_or(Error::Kernel("allocation too large"))?;
    if !address.is_multiple_of(PAGE as u64) || !free_range(address, end) {
        return Err(Error::Firmware("allocate", 0));
    }
    record(address, end)
}

pub fn allocate_data(bytes: usize, align: usize, below: Option<u64>) -> Result<u64, Error> {
    let size = round(bytes);
    let align = (align.max(PAGE)) as u64;
    let limit = below.unwrap_or(LOW_LIMIT).min(LOW_LIMIT);
    let st = state();
    let mut best = None;
    for r in st.map[..st.count].iter().filter(|r| r.kind == 1) {
        let lo = r.base.max(LOW_END);
        let mut top = r.end.min(limit);
        while top >= lo + size {
            let base = (top - size) & !(align - 1);
            if base < lo {
                break;
            }
            let end = base + size;
            if free_range(base, end) {
                if best.is_none_or(|b| base > b) {
                    best = Some(base);
                }
                break;
            }
            let blocker = st.map[..st.count]
                .iter()
                .filter(|o| o.kind != 1)
                .chain(st.used[..st.used_count].iter())
                .filter(|o| overlaps(o, base, end))
                .map(|o| o.base)
                .min();
            match blocker {
                Some(b) if b < top => top = b,
                _ => break,
            }
        }
    }
    let base = best.ok_or(Error::Firmware("allocate", 0))?;
    record(base, base + size)
}

pub fn free(address: u64, bytes: usize) {
    let st = state();
    let end = address + round(bytes);
    if let Some(i) = st.used[..st.used_count]
        .iter()
        .position(|r| r.base == address && r.end == end)
    {
        st.used.copy_within(i + 1..st.used_count, i);
        st.used_count -= 1;
    }
}
