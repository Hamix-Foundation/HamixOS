use microhx_abi::Rights;

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CapType {
    Null = 0,
    Untyped = 1,
    Endpoint = 2,
    Notification = 3,
    Reply = 4,
    CNode = 5,
    Tcb = 6,
    Frame = 7,
    PageTable = 8,
    VSpace = 9,
    AsidControl = 10,
    AsidPool = 11,
    IrqControl = 12,
    IrqHandler = 13,
    SchedContext = 14,
    SchedControl = 15,
    IoPortControl = 16,
    IoPort = 17,
    DomainSet = 18,
    IoSpaceControl = 19,
    IoDevice = 20,
    IoSpace = 21,
    IoPageTable = 22,
    Vcpu = 23,
    GuestSpace = 24,
    PlatformControl = 25,
    Timer = 26,
    DebugControl = 27,
}

const TYPE_BITS: u64 = 5;
const MAPPED_LEVEL_MASK: u64 = 0x7;
const IO_MAPPED: u64 = 1 << 3;
const GUEST_MAPPED: u64 = 1 << 4;
const MAPPED_PAGE_SHIFT: u64 = 5;
const MAPPED_PAGE_BITS: u64 = 44;
const MAPPED_OWNER_SHIFT: u64 = MAPPED_PAGE_SHIFT + MAPPED_PAGE_BITS;
pub const MAPPED_ADDRESS_BITS: usize = MAPPED_PAGE_BITS as usize + 12;
pub const MAPPED_OWNER_BITS: usize = 64 - MAPPED_OWNER_SHIFT as usize;

const fn mapping_word(owner: usize, address: usize, flags: u64, level: usize) -> u64 {
    (owner as u64) << MAPPED_OWNER_SHIFT
        | field(address as u64, 12, MAPPED_PAGE_BITS) << MAPPED_PAGE_SHIFT
        | flags
        | (level as u64 & MAPPED_LEVEL_MASK)
}
const TYPE_MASK: u64 = (1 << TYPE_BITS) - 1;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Cap {
    w0: u64,
    w1: u64,
}

const fn field(w: u64, shift: u64, bits: u64) -> u64 {
    (w >> shift) & ((1 << bits) - 1)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameSize {
    Small = 0,
    Large = 1,
    Huge = 2,
}

impl FrameSize {
    pub const fn bits(self) -> usize {
        match self {
            Self::Small => 12,
            Self::Large => 21,
            Self::Huge => 30,
        }
    }

    pub const fn from_bits(v: u64) -> Self {
        match v {
            0 => Self::Small,
            1 => Self::Large,
            _ => Self::Huge,
        }
    }

    pub fn level(self) -> usize {
        crate::arch::mmu::levels() - 1 - self as usize
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mapping {
    pub asid: usize,
    pub vaddr: usize,
}

impl Cap {
    pub const NULL: Cap = Cap { w0: 0, w1: 0 };

    pub fn cap_type(&self) -> CapType {
        match self.w0 & TYPE_MASK {
            1 => CapType::Untyped,
            2 => CapType::Endpoint,
            3 => CapType::Notification,
            4 => CapType::Reply,
            5 => CapType::CNode,
            6 => CapType::Tcb,
            7 => CapType::Frame,
            8 => CapType::PageTable,
            9 => CapType::VSpace,
            10 => CapType::AsidControl,
            11 => CapType::AsidPool,
            12 => CapType::IrqControl,
            13 => CapType::IrqHandler,
            14 => CapType::SchedContext,
            15 => CapType::SchedControl,
            16 => CapType::IoPortControl,
            17 => CapType::IoPort,
            18 => CapType::DomainSet,
            19 => CapType::IoSpaceControl,
            20 => CapType::IoDevice,
            21 => CapType::IoSpace,
            22 => CapType::IoPageTable,
            23 => CapType::Vcpu,
            24 => CapType::GuestSpace,
            25 => CapType::PlatformControl,
            26 => CapType::Timer,
            27 => CapType::DebugControl,
            _ => CapType::Null,
        }
    }

    pub fn is_null(&self) -> bool {
        self.cap_type() == CapType::Null
    }

    pub fn untyped(base: usize, size_bits: usize, device: bool) -> Cap {
        Cap {
            w0: CapType::Untyped as u64 | (device as u64) << 5 | (size_bits as u64) << 6 | ((base as u64 >> 4) << 12),
            w1: 0,
        }
    }

    pub fn untyped_base(&self) -> usize {
        ((self.w0 >> 12) << 4) as usize
    }

    pub fn untyped_bits(&self) -> usize {
        field(self.w0, 6, 6) as usize
    }

    pub fn untyped_device(&self) -> bool {
        field(self.w0, 5, 1) != 0
    }

    pub fn untyped_free(&self) -> usize {
        self.w1 as usize
    }

    pub fn set_untyped_free(&mut self, offset: usize) {
        self.w1 = offset as u64;
    }

    fn object(t: CapType, pa: usize, extra: u64) -> Cap {
        Cap {
            w0: t as u64 | ((pa as u64 >> 4) << 16) | (extra & 0x7ff) << 5,
            w1: 0,
        }
    }

    fn obj_pa(&self) -> usize {
        ((self.w0 >> 16) << 4) as usize
    }

    fn extra(&self) -> u64 {
        field(self.w0, 5, 11)
    }

    pub fn endpoint(pa: usize, badge: usize, rights: Rights) -> Cap {
        let mut c = Self::object(CapType::Endpoint, pa, rights.0 as u64);
        c.w1 = badge as u64;
        c
    }

    pub fn notification(pa: usize, badge: usize, rights: Rights) -> Cap {
        let mut c = Self::object(CapType::Notification, pa, rights.0 as u64);
        c.w1 = badge as u64;
        c
    }

    pub fn reply(pa: usize, can_grant: bool) -> Cap {
        Self::object(CapType::Reply, pa, can_grant as u64)
    }

    pub fn tcb(pa: usize) -> Cap {
        Self::object(CapType::Tcb, pa, 0)
    }

    pub fn sched_context(pa: usize) -> Cap {
        Self::object(CapType::SchedContext, pa, 0)
    }

    pub fn timer(pa: usize) -> Cap {
        Self::object(CapType::Timer, pa, 0)
    }

    pub fn sched_control(cpu: usize) -> Cap {
        Cap {
            w0: CapType::SchedControl as u64,
            w1: cpu as u64,
        }
    }

    pub fn io_port_control() -> Cap {
        Cap {
            w0: CapType::IoPortControl as u64,
            w1: 0,
        }
    }

    pub fn domain_set() -> Cap {
        Cap {
            w0: CapType::DomainSet as u64,
            w1: 0,
        }
    }

    pub fn platform_control() -> Cap {
        Cap {
            w0: CapType::PlatformControl as u64,
            w1: 0,
        }
    }

    pub fn debug_control() -> Cap {
        Cap {
            w0: CapType::DebugControl as u64,
            w1: 0,
        }
    }

    pub fn io_space_control() -> Cap {
        Cap {
            w0: CapType::IoSpaceControl as u64,
            w1: 0,
        }
    }

    pub fn io_device(id: usize) -> Cap {
        Cap {
            w0: CapType::IoDevice as u64,
            w1: id as u64,
        }
    }

    pub fn io_device_id(&self) -> usize {
        self.w1 as usize
    }

    pub fn io_space(pa: usize, domain: usize) -> Cap {
        Cap {
            w0: CapType::IoSpace as u64 | ((pa as u64 >> 12) << 12),
            w1: domain as u64,
        }
    }

    pub fn io_domain(&self) -> usize {
        self.w1 as usize
    }

    pub fn vcpu(pa: usize) -> Cap {
        Cap {
            w0: CapType::Vcpu as u64 | ((pa as u64 >> 12) << 12),
            w1: 0,
        }
    }

    pub fn guest_space(pa: usize, vmid: usize) -> Cap {
        Cap {
            w0: CapType::GuestSpace as u64 | ((pa as u64 >> 12) << 12),
            w1: vmid as u64,
        }
    }

    pub fn vmid(&self) -> usize {
        self.w1 as usize
    }

    pub fn guest_mapped(&self) -> bool {
        matches!(self.cap_type(), CapType::Frame | CapType::PageTable) && self.w1 & GUEST_MAPPED != 0
    }

    pub fn foreign_mapped(&self) -> bool {
        self.io_mapped() || self.guest_mapped()
    }

    pub fn with_guest_mapping(&self, vmid: usize, gpa: usize, level: usize) -> Cap {
        let mut c = *self;
        c.w1 = mapping_word(vmid, gpa, GUEST_MAPPED, level);
        c
    }

    pub fn io_page_table(pa: usize) -> Cap {
        Cap {
            w0: CapType::IoPageTable as u64 | ((pa as u64 >> 12) << 12),
            w1: 0,
        }
    }

    pub fn io_mapped(&self) -> bool {
        match self.cap_type() {
            CapType::Frame => self.w1 & IO_MAPPED != 0,
            CapType::IoPageTable => self.w1 != 0,
            _ => false,
        }
    }

    pub fn with_io_mapping(&self, domain: usize, iova: usize, level: usize) -> Cap {
        let mut c = *self;
        c.w1 = mapping_word(domain, iova, IO_MAPPED, level);
        c
    }

    pub fn io_port(first: u16, last: u16) -> Cap {
        Cap {
            w0: CapType::IoPort as u64,
            w1: first as u64 | (last as u64) << 16,
        }
    }

    pub fn io_ports(&self) -> (u16, u16) {
        (self.w1 as u16, (self.w1 >> 16) as u16)
    }

    pub fn cpu(&self) -> usize {
        self.w1 as u32 as usize
    }

    pub fn longest_period_us(&self) -> Option<usize> {
        match self.w1 >> 32 {
            0 => None,
            us => Some(us as usize),
        }
    }

    pub fn with_longest_period(&self, us: u32) -> Cap {
        let mut c = *self;
        c.w1 = u64::from(us) << 32 | self.cpu() as u64;
        c
    }

    pub fn cnode(pa: usize, radix: usize, guard_bits: usize, guard: usize) -> Cap {
        let mut c = Self::object(CapType::CNode, pa, radix as u64);
        c.w1 = (guard as u64) << 6 | guard_bits as u64;
        c
    }

    pub fn frame(pa: usize, size: FrameSize, rights: Rights, device: bool) -> Cap {
        Cap {
            w0: CapType::Frame as u64
                | (size as u64) << 5
                | ((rights.0 as u64) & 3) << 7
                | (device as u64) << 9
                | ((pa as u64 >> 12) << 12),
            w1: 0,
        }
    }

    pub fn page_table(pa: usize) -> Cap {
        Cap {
            w0: CapType::PageTable as u64 | ((pa as u64 >> 12) << 12),
            w1: 0,
        }
    }

    pub fn vspace(pa: usize) -> Cap {
        Cap {
            w0: CapType::VSpace as u64 | ((pa as u64 >> 12) << 12),
            w1: 0,
        }
    }

    pub fn asid_control() -> Cap {
        Cap {
            w0: CapType::AsidControl as u64,
            w1: 0,
        }
    }

    pub fn asid_pool(pa: usize, base: usize) -> Cap {
        Cap {
            w0: CapType::AsidPool as u64 | ((pa as u64 >> 12) << 12),
            w1: base as u64,
        }
    }

    pub fn irq_control() -> Cap {
        Cap {
            w0: CapType::IrqControl as u64,
            w1: 0,
        }
    }

    pub fn irq_handler(irq: usize) -> Cap {
        Cap {
            w0: CapType::IrqHandler as u64,
            w1: irq as u64,
        }
    }

    pub fn ptr(&self) -> usize {
        match self.cap_type() {
            CapType::Untyped => self.untyped_base(),
            CapType::Endpoint
            | CapType::Notification
            | CapType::Reply
            | CapType::Tcb
            | CapType::CNode
            | CapType::SchedContext
            | CapType::Timer => self.obj_pa(),
            CapType::Frame
            | CapType::PageTable
            | CapType::VSpace
            | CapType::AsidPool
            | CapType::IoSpace
            | CapType::IoPageTable
            | CapType::Vcpu
            | CapType::GuestSpace => ((self.w0 >> 12) << 12) as usize,
            _ => 0,
        }
    }

    pub fn rights(&self) -> Rights {
        match self.cap_type() {
            CapType::Endpoint | CapType::Notification => Rights((self.extra() & 0xf) as usize),
            CapType::Frame => Rights(field(self.w0, 7, 2) as usize),
            _ => Rights::ALL,
        }
    }

    pub fn with_rights(&self, mask: Rights) -> Cap {
        let mut c = *self;
        match self.cap_type() {
            CapType::Endpoint | CapType::Notification => {
                let r = self.rights().intersect(mask).0 as u64;
                c.w0 = (c.w0 & !(0xf << 5)) | r << 5;
            }
            CapType::Frame => {
                let r = self.rights().intersect(mask).0 as u64 & 3;
                c.w0 = (c.w0 & !(3 << 7)) | r << 7;
            }
            CapType::Reply if !mask.contains(Rights::GRANT) => c.w0 &= !(1 << 5),
            _ => {}
        }
        c
    }

    pub fn badge(&self) -> usize {
        match self.cap_type() {
            CapType::Endpoint | CapType::Notification => self.w1 as usize,
            _ => 0,
        }
    }

    pub fn with_badge(&self, badge: usize) -> Cap {
        let mut c = *self;
        c.w1 = badge as u64;
        c
    }

    pub fn reply_can_grant(&self) -> bool {
        self.extra() & 1 != 0
    }

    pub fn cnode_radix(&self) -> usize {
        field(self.w0, 5, 6) as usize
    }

    pub fn cnode_guard_bits(&self) -> usize {
        (self.w1 & 0x3f) as usize
    }

    pub fn cnode_guard(&self) -> usize {
        (self.w1 >> 6) as usize
    }

    pub fn with_guard(&self, guard: usize, guard_bits: usize) -> Cap {
        let mut c = *self;
        c.w1 = (guard as u64) << 6 | guard_bits as u64;
        c
    }

    pub fn frame_size(&self) -> FrameSize {
        FrameSize::from_bits(field(self.w0, 5, 2))
    }

    pub fn frame_device(&self) -> bool {
        field(self.w0, 9, 1) != 0
    }

    pub fn mapping(&self) -> Option<Mapping> {
        match self.cap_type() {
            CapType::Frame | CapType::PageTable | CapType::IoPageTable => {
                let asid = (self.w1 >> MAPPED_OWNER_SHIFT) as usize;
                (asid != 0).then_some(Mapping {
                    asid,
                    vaddr: (field(self.w1, MAPPED_PAGE_SHIFT, MAPPED_PAGE_BITS) << 12) as usize,
                })
            }
            CapType::VSpace => {
                let asid = self.w1 as usize;
                (asid != 0).then_some(Mapping { asid, vaddr: 0 })
            }
            _ => None,
        }
    }

    pub fn pt_level(&self) -> usize {
        (self.w1 & MAPPED_LEVEL_MASK) as usize
    }

    pub fn with_mapping(&self, m: Option<Mapping>, level: usize) -> Cap {
        let mut c = *self;
        c.w1 = match (self.cap_type(), m) {
            (CapType::VSpace, Some(m)) => m.asid as u64,
            (_, Some(m)) => mapping_word(m.asid, m.vaddr, 0, level),
            (_, None) => 0,
        };
        c
    }

    pub fn asid_base(&self) -> usize {
        self.w1 as usize
    }

    pub fn irq(&self) -> usize {
        self.w1 as usize
    }

    pub fn object_size_bits(&self) -> usize {
        use microhx_abi::object::*;
        match self.cap_type() {
            CapType::Untyped => self.untyped_bits(),
            CapType::Endpoint => ENDPOINT_BITS,
            CapType::Notification => NOTIFICATION_BITS,
            CapType::Reply => REPLY_BITS,
            CapType::Tcb => TCB_BITS,
            CapType::SchedContext => SCHED_CONTEXT_BITS,
            CapType::Timer => TIMER_BITS,
            CapType::CNode => self.cnode_radix() + SLOT_BITS,
            CapType::Frame => self.frame_size().bits(),
            CapType::PageTable | CapType::VSpace | CapType::AsidPool | CapType::IoPageTable => PAGE_BITS,
            CapType::IoSpace => IO_SPACE_BITS,
            CapType::Vcpu => VCPU_BITS,
            CapType::GuestSpace => GUEST_SPACE_BITS,
            _ => 0,
        }
    }

    pub fn is_physical(&self) -> bool {
        !matches!(
            self.cap_type(),
            CapType::Null
                | CapType::AsidControl
                | CapType::IrqControl
                | CapType::IrqHandler
                | CapType::SchedControl
                | CapType::IoPortControl
                | CapType::IoPort
                | CapType::DomainSet
                | CapType::IoSpaceControl
                | CapType::IoDevice
                | CapType::PlatformControl
                | CapType::DebugControl
        )
    }

    pub fn same_region_as(&self, other: &Cap) -> bool {
        match self.cap_type() {
            CapType::Untyped => {
                if !other.is_physical() {
                    return false;
                }
                let base = self.untyped_base();
                let end = base + (1usize << self.untyped_bits()) - 1;
                let ob = other.ptr();
                let oe = ob + (1usize << other.object_size_bits()) - 1;
                base <= ob && oe <= end && ob <= oe
            }
            CapType::IrqControl => matches!(other.cap_type(), CapType::IrqControl | CapType::IrqHandler),
            CapType::IrqHandler => other.cap_type() == CapType::IrqHandler && other.irq() == self.irq(),
            CapType::SchedControl => other.cap_type() == CapType::SchedControl && other.cpu() == self.cpu(),
            CapType::IoPortControl => matches!(other.cap_type(), CapType::IoPortControl | CapType::IoPort),
            CapType::IoPort => other.cap_type() == CapType::IoPort && other.io_ports() == self.io_ports(),
            CapType::AsidControl => matches!(other.cap_type(), CapType::AsidControl | CapType::AsidPool),
            CapType::DomainSet => other.cap_type() == CapType::DomainSet,
            CapType::PlatformControl => other.cap_type() == CapType::PlatformControl,
            CapType::DebugControl => other.cap_type() == CapType::DebugControl,
            CapType::IoSpaceControl => matches!(other.cap_type(), CapType::IoSpaceControl | CapType::IoDevice),
            CapType::IoDevice => other.cap_type() == CapType::IoDevice && other.io_device_id() == self.io_device_id(),
            CapType::Null => false,
            t => {
                t == other.cap_type()
                    && self.ptr() == other.ptr()
                    && (t != CapType::Frame || self.frame_size() == other.frame_size())
            }
        }
    }

    pub fn same_object_as(&self, other: &Cap) -> bool {
        if self.cap_type() == CapType::Untyped {
            return other.cap_type() == CapType::Untyped
                && self.untyped_base() == other.untyped_base()
                && self.untyped_bits() == other.untyped_bits();
        }
        if matches!(
            (self.cap_type(), other.cap_type()),
            (CapType::IrqControl, CapType::IrqHandler)
                | (CapType::IoPortControl, CapType::IoPort)
                | (CapType::IoSpaceControl, CapType::IoDevice)
        ) {
            return false;
        }
        self.same_region_as(other)
    }
}

impl core::fmt::Debug for Cap {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{:?}({:#x})", self.cap_type(), self.ptr())
    }
}
