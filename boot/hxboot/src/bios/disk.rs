use crate::error::Error;
use crate::global::Global;
use crate::rm::{self, CARRY, Regs};

pub const SECTOR: usize = 512;
const CHUNK: usize = 64;

#[repr(C, align(16))]
struct Dap {
    size: u8,
    zero: u8,
    count: u16,
    offset: u16,
    segment: u16,
    lba: u64,
}

#[unsafe(link_section = ".lowdata")]
static mut DAP: Dap = Dap {
    size: 16,
    zero: 0,
    count: 0,
    offset: 0,
    segment: 0,
    lba: 0,
};

#[repr(C, align(4096))]
struct Bounce([u8; CHUNK * SECTOR]);

static BOUNCE: Global<Bounce> = Global::new(Bounce([0; CHUNK * SECTOR]));

unsafe extern "C" {
    static hxboot_boot_drive: u8;
    static hxboot_boot_shift: u8;
}

pub struct Disk {
    pub drive: u8,
    block_shift: u8,
}

fn boot_block_shift(drive: u8) -> u8 {
    let (boot, shift) = unsafe {
        (
            (&raw const hxboot_boot_drive).read_volatile(),
            (&raw const hxboot_boot_shift).read_volatile(),
        )
    };
    if drive == boot { shift } else { 0 }
}

impl Disk {
    pub fn open(drive: u8) -> Result<Self, Error> {
        let block_shift = boot_block_shift(drive);
        if block_shift != 0 {
            return Ok(Self { drive, block_shift });
        }
        let mut r = Regs {
            eax: 0x4100,
            ebx: 0x55aa,
            edx: u32::from(drive),
            ..Regs::default()
        };
        rm::int(0x13, &mut r);
        if r.eflags & CARRY != 0 || r.ebx & 0xffff != 0xaa55 || r.ecx & 1 == 0 {
            return Err(Error::Missing("INT 13h extended disk access"));
        }
        Ok(Self { drive, block_shift })
    }

    fn read_blocks(&self, lba: u64, count: usize) -> Result<(), Error> {
        let bounce = BOUNCE.get().0.as_ptr() as usize;
        let (segment, offset) = rm::segment(bounce);
        let dap = &raw mut DAP;
        let mut status = 0;
        for _ in 0..3 {
            unsafe {
                dap.write_volatile(Dap {
                    size: 16,
                    zero: 0,
                    count: count as u16,
                    offset,
                    segment,
                    lba,
                })
            };
            let (dseg, doff) = rm::segment(dap as usize);
            let mut r = Regs {
                eax: 0x4200,
                edx: u32::from(self.drive),
                esi: u32::from(doff),
                ds: dseg,
                ..Regs::default()
            };
            rm::int(0x13, &mut r);
            if r.eflags & CARRY == 0 {
                return Ok(());
            }
            status = (r.eax >> 8) & 0xff;
            let mut reset = Regs {
                edx: u32::from(self.drive),
                ..Regs::default()
            };
            rm::int(0x13, &mut reset);
        }
        Err(Error::Firmware("INT 13h read", status as usize))
    }

    pub fn read(&self, lba: u64, out: &mut [u8]) -> Result<(), Error> {
        assert!(out.len().is_multiple_of(SECTOR));
        let sectors_per_block = 1usize << self.block_shift;
        let mut done = 0;
        let mut lba = lba;
        while done < out.len() {
            let skipped = lba as usize % sectors_per_block;
            let count = ((out.len() - done) / SECTOR).min(CHUNK - skipped);
            self.read_blocks(lba >> self.block_shift, (skipped + count).div_ceil(sectors_per_block))?;
            let bytes = count * SECTOR;
            let bounce = &BOUNCE.get().0[skipped * SECTOR..];
            out[done..done + bytes].copy_from_slice(&bounce[..bytes]);
            done += bytes;
            lba += count as u64;
        }
        Ok(())
    }
}
