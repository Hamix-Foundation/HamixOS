#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct UserContext {
    pub x: [usize; 32],
    pub pc: usize,
    pub sstatus: usize,
    pub percpu: usize,
    pub scause: usize,
    pub stval: usize,
}

const SSTATUS_SPIE: usize = 1 << 5;
const SSTATUS_KEEP: usize = super::fpu::SSTATUS_FS | super::fpu::SSTATUS_VS;

const FRAME_ORDER: [usize; 30] = [
    10, 11, 12, 13, 14, 15, 16, 17, 1, 3, 4, 5, 6, 7, 28, 29, 30, 31, 8, 9, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27,
];

impl UserContext {
    pub const FRAME_REGS: usize = 32;

    pub fn init_user(&mut self, entry: usize, sp: usize, arg: usize) {
        *self = Self::default();
        self.pc = entry;
        self.x[2] = sp;
        self.x[10] = arg;
        self.sanitise();
    }

    pub fn sanitise(&mut self) {
        self.sstatus = (self.sstatus & SSTATUS_KEEP) | SSTATUS_SPIE;
        self.x[0] = 0;
    }

    pub fn reg(&self, i: usize) -> usize {
        self.x[10 + i.min(7)]
    }

    pub fn set_reg(&mut self, i: usize, v: usize) {
        self.x[10 + i.min(7)] = v;
    }

    pub fn frame_reg(&self, i: usize) -> usize {
        match i {
            0 => self.pc,
            1 => self.x[2],
            2..=31 => self.x[FRAME_ORDER[i - 2]],
            _ => 0,
        }
    }

    pub fn set_frame_reg(&mut self, i: usize, v: usize) {
        match i {
            0 => self.pc = v,
            1 => self.x[2] = v,
            2..=31 => self.x[FRAME_ORDER[i - 2]] = v,
            _ => {}
        }
    }

    pub fn set_tls(&mut self, v: usize) {
        self.x[4] = v;
    }

    pub fn syscall_restart(&mut self) {}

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
        self.x[2]
    }
}
