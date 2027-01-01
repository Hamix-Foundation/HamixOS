#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct UserContext {
    pub fs_base: usize,
    pub gs_base: usize,
    pub r15: usize,
    pub r14: usize,
    pub r13: usize,
    pub r12: usize,
    pub r11: usize,
    pub r10: usize,
    pub r9: usize,
    pub r8: usize,
    pub rbp: usize,
    pub rdi: usize,
    pub rsi: usize,
    pub rdx: usize,
    pub rcx: usize,
    pub rbx: usize,
    pub rax: usize,
    pub vector: usize,
    pub error: usize,
    pub rip: usize,
    pub cs: usize,
    pub rflags: usize,
    pub rsp: usize,
    pub ss: usize,
}

pub const USER_CS: usize = 0x23;
pub const USER_SS: usize = 0x1b;
const RFLAGS_IF: usize = 1 << 9;
const RFLAGS_USER: usize = 0xcd5;

impl UserContext {
    pub const FRAME_REGS: usize = 20;

    pub fn init_user(&mut self, entry: usize, sp: usize, arg: usize) {
        *self = Self::default();
        self.rip = entry;
        self.rsp = sp;
        self.rdi = arg;
        self.sanitise();
    }

    pub fn keep_pc_canonical(&mut self) {
        if self.rip >= super::layout::user_top() {
            self.rip = 0;
        }
    }

    pub fn sanitise(&mut self) {
        self.cs = USER_CS;
        self.ss = USER_SS;
        self.rflags = (self.rflags & RFLAGS_USER) | RFLAGS_IF | 2;
        self.keep_pc_canonical();
        if self.fs_base >= super::layout::user_top() {
            self.fs_base = 0;
        }
        if self.gs_base >= super::layout::user_top() {
            self.gs_base = 0;
        }
    }

    pub fn reg(&self, i: usize) -> usize {
        match i {
            0 => self.rdi,
            1 => self.rsi,
            2 => self.rdx,
            3 => self.r10,
            4 => self.r8,
            5 => self.r9,
            6 => self.r12,
            _ => self.rax,
        }
    }

    pub fn set_reg(&mut self, i: usize, v: usize) {
        match i {
            0 => self.rdi = v,
            1 => self.rsi = v,
            2 => self.rdx = v,
            3 => self.r10 = v,
            4 => self.r8 = v,
            5 => self.r9 = v,
            6 => self.r12 = v,
            _ => self.rax = v,
        }
    }

    fn frame_slot(&mut self, i: usize) -> Option<&mut usize> {
        Some(match i {
            0 => &mut self.rip,
            1 => &mut self.rsp,
            2 => &mut self.rdi,
            3 => &mut self.rsi,
            4 => &mut self.rdx,
            5 => &mut self.rcx,
            6 => &mut self.r8,
            7 => &mut self.r9,
            8 => &mut self.rax,
            9 => &mut self.rbx,
            10 => &mut self.rbp,
            11 => &mut self.r10,
            12 => &mut self.r11,
            13 => &mut self.r12,
            14 => &mut self.r13,
            15 => &mut self.r14,
            16 => &mut self.r15,
            17 => &mut self.rflags,
            18 => &mut self.fs_base,
            19 => &mut self.gs_base,
            _ => return None,
        })
    }

    pub fn frame_reg(&self, i: usize) -> usize {
        let mut copy = *self;
        copy.frame_slot(i).map_or(0, |r| *r)
    }

    pub fn set_frame_reg(&mut self, i: usize, v: usize) {
        if let Some(r) = self.frame_slot(i) {
            *r = v;
        }
    }

    pub fn set_tls(&mut self, v: usize) {
        self.fs_base = v;
    }

    pub fn syscall_restart(&mut self) {
        self.rip = self.rip.wrapping_sub(2);
    }

    pub fn syscall_undo(&mut self) {
        self.rip = self.rip.wrapping_sub(2);
    }

    pub fn syscall_advance(&mut self) {
        self.rip = self.rip.wrapping_add(2);
    }

    pub fn pc(&self) -> usize {
        self.rip
    }

    pub fn set_pc(&mut self, v: usize) {
        self.rip = v;
    }

    pub fn sp(&self) -> usize {
        self.rsp
    }
}
