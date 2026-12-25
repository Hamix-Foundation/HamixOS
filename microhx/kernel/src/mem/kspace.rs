use crate::arch::mmu;
use crate::boot::{BootParams, Region};
use crate::kaslr::DEVICE_SPAN;
use crate::sync::Global;

use super::paging::{self, Attr};
use super::{PAGE_SIZE, align_down, align_up, frames, kernel_image, virt_to_phys};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Owner {
    Kernel,
    Shared,
}

#[derive(Clone, Copy)]
struct DeviceMapping {
    va: usize,
    pa: usize,
    len: usize,
    owner: Owner,
}

const NO_MAPPING: DeviceMapping = DeviceMapping {
    va: 0,
    pa: 0,
    len: 0,
    owner: Owner::Kernel,
};

const MAX_DEVICES: usize = 64;
const MAX_FIRMWARE: usize = 64;
const MAX_FIRMWARE_LEN: usize = 16 << 20;

struct KSpace {
    root: usize,
    next: usize,
    end: usize,
    devices: [DeviceMapping; MAX_DEVICES],
    count: usize,
    firmware: [DeviceMapping; MAX_FIRMWARE],
    firmware_count: usize,
}

static KSPACE: Global<KSpace> = Global::new(KSpace {
    root: 0,
    next: 0,
    end: 0,
    devices: [NO_MAPPING; MAX_DEVICES],
    count: 0,
    firmware: [NO_MAPPING; MAX_FIRMWARE],
    firmware_count: 0,
});

pub fn init_boot(root: usize) {
    KSPACE.get().root = root;
}

pub fn root() -> usize {
    KSPACE.get().root
}

fn alloc_table() -> Option<usize> {
    frames::alloc_page()
}

fn window() -> &'static mut KSpace {
    let k = KSPACE.get();
    if k.next == 0 {
        k.next = crate::kaslr::device_base();
        k.end = k.next + DEVICE_SPAN;
    }
    k
}

pub fn device_window() -> Region {
    let k = window();
    Region::new(k.end - DEVICE_SPAN, k.end)
}

pub fn map_device(pa: usize, size: usize) -> usize {
    map_device_as(pa, size, Owner::Kernel)
}

pub fn map_shared_device(pa: usize, size: usize) -> usize {
    map_device_as(pa, size, Owner::Shared)
}

fn map_device_as(pa: usize, size: usize, owner: Owner) -> usize {
    let k = window();
    let base = align_down(pa, PAGE_SIZE);
    let len = align_up(pa - base + size, PAGE_SIZE);
    if let Some(d) = k.devices[..k.count]
        .iter()
        .find(|d| d.owner == owner && d.pa <= base && base + len <= d.pa + d.len)
    {
        return d.va + (pa - d.pa);
    }
    assert!(
        k.count < MAX_DEVICES && k.next + len <= k.end,
        "device window exhausted"
    );
    let va = k.next;
    paging::map_range(k.root, va, base, len, Attr::KERNEL_DEVICE, &mut alloc_table).expect("map_device");
    (0..len).step_by(PAGE_SIZE).for_each(|o| mmu::flush_page(va + o));
    k.devices[k.count] = DeviceMapping {
        va,
        pa: base,
        len,
        owner,
    };
    k.count += 1;
    k.next = va + len + PAGE_SIZE;
    va + (pa - base)
}

pub fn map_firmware(pa: usize, size: usize) -> Option<usize> {
    let k = window();
    let end = pa.checked_add(size.max(1))?;
    let base = align_down(pa, PAGE_SIZE);
    let len = align_up(end, PAGE_SIZE).checked_sub(base)?;
    if len > MAX_FIRMWARE_LEN || end > crate::arch::phys_limit() {
        return None;
    }
    if let Some(d) = k.firmware[..k.firmware_count]
        .iter()
        .find(|d| d.pa <= base && base + len <= d.pa + d.len)
    {
        return Some(d.va + (pa - d.pa));
    }
    if k.firmware_count == MAX_FIRMWARE || k.next + len > k.end {
        return None;
    }
    let va = k.next;
    paging::map_range(k.root, va, base, len, Attr::KERNEL_RO, &mut alloc_table).ok()?;
    (0..len).step_by(PAGE_SIZE).for_each(|o| mmu::flush_page(va + o));
    k.firmware[k.firmware_count] = DeviceMapping {
        va,
        pa: base,
        len,
        owner: Owner::Kernel,
    };
    k.firmware_count += 1;
    k.next = va + len + PAGE_SIZE;
    Some(va + (pa - base))
}

pub fn device_pa(va: usize) -> Option<usize> {
    let k = KSPACE.get();
    k.devices[..k.count]
        .iter()
        .find(|d| d.va <= va && va < d.va + d.len)
        .map(|d| d.pa + (va - d.va))
}

pub fn kernel_devices_on_page(pa: usize) -> usize {
    let page = Region::new(align_down(pa, PAGE_SIZE), align_down(pa, PAGE_SIZE) + PAGE_SIZE);
    device_regions()
        .filter(|r| r.start < page.end && page.start < r.end)
        .count()
}

pub fn device_regions() -> impl Iterator<Item = Region> {
    let k = KSPACE.get();
    k.devices[..k.count]
        .iter()
        .filter(|d| d.owner == Owner::Kernel)
        .map(|d| Region::new(d.pa, d.pa + d.len))
}

pub fn build_final(params: &mut BootParams) {
    mmu::select_final(params.cmdline);
    let k = window();
    let span = align_up(params.ram.iter().map(|r| r.end).max().unwrap_or(0), 1 << 30);
    let physmap = crate::kaslr::physmap_base(span);
    let root = mmu::alloc_kernel_root().expect("kernel root table");
    let img = kernel_image();
    let sections = [
        (img.text, Attr::KERNEL_RX),
        (img.rodata, Attr::KERNEL_RO),
        (img.data, Attr::KERNEL_RW),
    ];
    for (r, attr) in sections {
        let start = align_down(r.start, PAGE_SIZE);
        let end = align_up(r.end, PAGE_SIZE);
        paging::map_range(root, start, virt_to_phys(start), end - start, attr, &mut alloc_table)
            .expect("map kernel image");
    }
    for r in params.ram.iter() {
        let r = r.align_inward(PAGE_SIZE);
        if r.is_empty() {
            continue;
        }
        paging::map_range(
            root,
            physmap + r.start,
            r.start,
            r.len(),
            Attr::KERNEL_RW,
            &mut alloc_table,
        )
        .expect("map physmap");
    }
    for d in &k.devices[..k.count] {
        paging::map_range(root, d.va, d.pa, d.len, Attr::KERNEL_DEVICE, &mut alloc_table).expect("remap device");
    }
    for d in &k.firmware[..k.firmware_count] {
        paging::map_range(root, d.va, d.pa, d.len, Attr::KERNEL_RO, &mut alloc_table).expect("remap firmware");
    }
    let old = super::move_physmap(physmap);
    mmu::activate_kernel(root);
    k.root = root;
    params.rebase(old, physmap, span);
    frames::set_window(Region::new(0, usize::MAX));
}
