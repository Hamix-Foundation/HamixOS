#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct UserContext {
    pub x: [usize; 31],
    pub sp: usize,
    pub pc: usize,
    pub spsr: usize,
    pub tpidr: usize,
    pub esr: usize,
    pub far: usize,
}

const SPSR_FLAGS: usize = 0xf000_0000;

impl UserContext {
    pub const FRAME_REGS: usize = 34;

    pub fn init_user(&mut self, entry: usize, sp: usize, arg: usize) {
        *self = Self::default();
        self.pc = entry;
        self.sp = sp;
        self.x[0] = arg;
        self.sanitise();
    }

    pub fn sanitise(&mut self) {
        self.spsr &= SPSR_FLAGS;
    }

    pub fn reg(&self, i: usize) -> usize {
        self.x[i.min(7)]
    }

    pub fn set_reg(&mut self, i: usize, v: usize) {
        self.x[i.min(7)] = v;
    }

    pub fn frame_reg(&self, i: usize) -> usize {
        match i {
            0 => self.pc,
            1 => self.sp,
            2..=32 => self.x[i - 2],
            33 => self.tpidr,
            _ => 0,
        }
    }

    pub fn set_frame_reg(&mut self, i: usize, v: usize) {
        match i {
            0 => self.pc = v,
            1 => self.sp = v,
            2..=32 => self.x[i - 2] = v,
            33 => self.tpidr = v,
            _ => {}
        }
    }

    pub fn set_tls(&mut self, v: usize) {
        self.tpidr = v;
    }

    pub fn syscall_restart(&mut self) {
        self.pc = self.pc.wrapping_sub(4);
    }

    pub fn syscall_undo(&mut self) {
        self.pc = self.pc.wrapping_sub(4);
    }

    pub fn syscall_advance(&mut self) {
        self.pc = self.pc.wrapping_add(4);
    }

    pub fn pc(&self) -> usize {
        self.pc
    }

    pub fn set_pc(&mut self, v: usize) {
        self.pc = v;
    }

    pub fn sp(&self) -> usize {
        self.sp
    }
}
