use microhx_abi::object::MAX_SLOT_RANGE;
use microhx_abi::syscall::{REG_CPTR, REG_DEBUG_CONTROL, REG_REPLY, REG_SYSNO};
use microhx_abi::{CapKind, Error, Label, ObjectType, Rights, Syscall};

use crate::cap::lookup::{WORD_BITS, lookup_cap, lookup_exact, slot_of};
use crate::cap::{Cap, CapType, Cte, cte, mdb};
use crate::fault::{self, Fault};
use crate::ipc;
use crate::object::endpoint::{self, SendArgs};
use crate::object::notification::{self, Notification};
use crate::object::reply::{self, Reply};
use crate::object::sched_context::{self, SchedContext};
use crate::object::tcb::{self, Tcb};
use crate::object::{ioport, irq, obj, untyped, vspace};
use crate::sched;

pub struct Words {
    buf: [usize; 64],
    len: usize,
}

impl Words {
    fn none() -> Self {
        Self { buf: [0; 64], len: 0 }
    }

    fn one(v: usize) -> Self {
        let mut w = Self::none();
        w.push(v);
        w
    }

    fn push(&mut self, v: usize) {
        self.buf[self.len] = v;
        self.len += 1;
    }
}

type InvResult = Result<Words, Error>;

pub fn handle(t: &mut Tcb) -> ! {
    let number = t.ctx.reg(REG_SYSNO);
    crate::trace::record_as(crate::trace::Kind::Syscall, t.tid, number);
    let call = Syscall::from_word(number).filter(|s| crate::config::DEBUG_SYSCALLS || !s.is_debug());
    match call {
        Some(debug) if debug.needs_debug_control() && !holds_debug_control(t) => {
            ipc::set_error(t, Error::IllegalOperation)
        }
        Some(Syscall::Call) => {
            crate::fastpath::call(t);
            invoke(t, true, true)
        }
        Some(Syscall::Send) => invoke(t, true, false),
        Some(Syscall::NbSend) => invoke(t, false, false),
        Some(Syscall::Recv) => receive(t, true),
        Some(Syscall::NbRecv) => receive(t, false),
        Some(Syscall::ReplyRecv) => {
            crate::fastpath::reply_recv(t);
            reply_via(t, t.ctx.reg(REG_REPLY));
            receive(t, true)
        }
        Some(Syscall::Wait) => wait(t, true),
        Some(Syscall::NbWait) => wait(t, false),
        Some(Syscall::Yield) => sched::rotate(t),
        Some(Syscall::DebugPutChar) => write_debug(t, &[t.ctx.reg(REG_CPTR) as u8], true),
        Some(Syscall::DebugLogRead) => log_read(t),
        Some(Syscall::DebugPutString) => put_string(t),
        Some(Syscall::DebugConsoleRead) => match crate::console::typed() {
            Some((count, bytes)) => ipc::set_reply(t, 0, &[count, usize::from_le_bytes(bytes)]),
            None => ipc::set_error(t, Error::IllegalOperation),
        },
        Some(Syscall::DebugClock) => {
            let words = [
                crate::time::irqs(),
                crate::time::now() as usize,
                crate::time::frequency() as usize,
                crate::smp::shootdowns(),
                crate::smp::global_entries(),
            ];
            ipc::set_reply(t, 0, &words)
        }
        Some(Syscall::DebugCounters) => match crate::trace::counters(t.ctx.reg(REG_CPTR)) {
            Some(words) => ipc::set_reply(t, 0, &words),
            None => ipc::set_error(t, Error::InvalidArgument),
        },
        Some(Syscall::DebugTraceControl) => {
            let (old, head) = crate::trace::control(t.ctx.reg(REG_CPTR));
            let words = [old, head, t.tid as usize, crate::config::TRACE_BUFFER];
            ipc::set_reply(t, 0, &words)
        }
        Some(Syscall::DebugTraceRead) => trace_read(t),
        Some(Syscall::DebugIdle) => match crate::idle::stats(t.ctx.reg(REG_CPTR)) {
            Some(words) => ipc::set_reply(t, 0, &words),
            None => ipc::set_error(t, Error::InvalidArgument),
        },
        Some(Syscall::DebugCoverage) => {
            let words = crate::coverage::scan();
            ipc::set_reply(t, 0, &words)
        }
        Some(Syscall::DebugHalt) => {
            crate::kprintln!("microhx: halt requested by '{}'", t.name());
            crate::arch::shutdown()
        }
        None => fault::raise(t, Fault::UnknownSyscall { number, pc: t.ctx.pc() }),
    }
    sched::exit_kernel()
}

fn put_string(t: &mut Tcb) {
    use microhx_abi::syscall::{DEBUG_STRING_BYTES, DEBUG_STRING_UNLOGGED, LOG_BYTES_OFFSET, REG_INFO};
    let len = t.ctx.reg(REG_CPTR);
    let logged = t.ctx.reg(REG_INFO) & DEBUG_STRING_UNLOGGED == 0;
    let Some(buf) = t.ipc_buffer_ptr() else {
        ipc::set_error(t, Error::IllegalOperation);
        return;
    };
    if len > DEBUG_STRING_BYTES {
        ipc::set_error(t, Error::RangeError);
        return;
    }
    let msg = unsafe { &(*buf).msg };
    let bytes = unsafe { core::slice::from_raw_parts(msg[LOG_BYTES_OFFSET..].as_ptr() as *const u8, len) };
    write_debug(t, bytes, logged);
}

fn write_debug(t: &Tcb, bytes: &[u8], logged: bool) {
    match holds_debug_control(t) {
        true => crate::log::write_user(bytes, logged),
        false => crate::log::write_untrusted(bytes),
    }
}

fn holds_debug_control(t: &Tcb) -> bool {
    peek(t, t.ctx.reg(REG_DEBUG_CONTROL)).is_some_and(|c| c.cap_type() == CapType::DebugControl)
}

fn log_read(t: &mut Tcb) {
    use microhx_abi::message::MSG_MAX_LENGTH;
    use microhx_abi::syscall::LOG_BYTES_OFFSET;
    let pos = t.ctx.reg(REG_CPTR);
    let Some(buf) = t.ipc_buffer_ptr() else {
        ipc::set_error(t, Error::IllegalOperation);
        return;
    };
    let msg = unsafe { &mut (*buf).msg };
    let words = &mut msg[LOG_BYTES_OFFSET..MSG_MAX_LENGTH];
    let bytes = unsafe { core::slice::from_raw_parts_mut(words.as_mut_ptr() as *mut u8, words.len() * 8) };
    let (start, n) = crate::log::read(pos, bytes);
    ipc::set_reply(t, 0, &[start, n, crate::log::head()]);
}

fn trace_read(t: &mut Tcb) {
    use microhx_abi::trace::{EVENTS_OFFSET, EVENTS_PER_READ, Event};
    let pos = t.ctx.reg(REG_CPTR);
    let Some(buf) = t.ipc_buffer_ptr() else {
        ipc::set_error(t, Error::IllegalOperation);
        return;
    };
    let msg = unsafe { &mut (*buf).msg };
    let words = &mut msg[EVENTS_OFFSET..];
    let events = unsafe { core::slice::from_raw_parts_mut(words.as_mut_ptr() as *mut Event, EVENTS_PER_READ) };
    let (start, n, head) = crate::trace::read(pos, events);
    ipc::set_reply(t, 0, &[start, n, head]);
}

fn peek(t: &Tcb, cptr: usize) -> Option<Cap> {
    lookup_cap(t.cspace.cap, cptr).ok().map(|(_, c)| c)
}

fn local_reply(t: &Tcb) -> bool {
    match peek(t, t.ctx.reg(REG_REPLY)) {
        Some(c) if c.cap_type() == CapType::Reply => crate::cluster::local_pa(c.ptr()),
        _ => true,
    }
}

fn sends_locally(t: &Tcb, cptr: usize) -> bool {
    match peek(t, cptr) {
        None => true,
        Some(c) => {
            matches!(c.cap_type(), CapType::Endpoint | CapType::Notification | CapType::Reply)
                && crate::cluster::local_pa(c.ptr())
        }
    }
}

fn hands_over_caps(ep: &endpoint::Endpoint) -> bool {
    if ep.state != endpoint::EpState::Send {
        return false;
    }
    let Some(sender) = (unsafe { ep.head.as_ref() }) else {
        return false;
    };
    matches!(sender.state, tcb::State::BlockedOnSend { grant: true, .. })
        && !sender.in_fault
        && ipc::info(sender).extra_caps() > 0
}

fn receives_locally(t: &Tcb, cptr: usize) -> bool {
    match peek(t, cptr) {
        Some(c) if c.cap_type() == CapType::Endpoint => {
            crate::cluster::local_pa(c.ptr()) && local_reply(t) && !hands_over_caps(obj(c.ptr()))
        }
        Some(c) if c.cap_type() == CapType::Notification => crate::cluster::local_pa(c.ptr()),
        _ => true,
    }
}

pub fn local(t: &Tcb) -> bool {
    if crate::cluster::count() == 1 {
        return true;
    }
    let plain = ipc::info(t).extra_caps() == 0;
    let cptr = t.ctx.reg(REG_CPTR);
    match Syscall::from_word(t.ctx.reg(REG_SYSNO)) {
        Some(Syscall::Call | Syscall::Send | Syscall::NbSend) => plain && sends_locally(t, cptr),
        Some(Syscall::Recv | Syscall::NbRecv | Syscall::Wait | Syscall::NbWait) => receives_locally(t, cptr),
        Some(Syscall::ReplyRecv) => plain && local_reply(t) && receives_locally(t, cptr),
        Some(Syscall::Yield) => true,
        _ => false,
    }
}

fn invoke(t: &mut Tcb, blocking: bool, call: bool) {
    let cptr = t.ctx.reg(REG_CPTR);
    let (slot, cap) = match lookup_cap(t.cspace.cap, cptr) {
        Ok(found) => found,
        Err(_) => {
            if call {
                ipc::set_error(t, Error::InvalidCapability);
            }
            return;
        }
    };
    match cap.cap_type() {
        CapType::Endpoint | CapType::Reply if !crate::cluster::local_pa(cap.ptr()) => {
            if call {
                ipc::set_error(t, Error::IllegalOperation);
            }
        }
        CapType::Endpoint => {
            if !cap.rights().contains(Rights::WRITE) {
                if call {
                    ipc::set_error(t, Error::InvalidCapability);
                }
                return;
            }
            let args = SendArgs {
                badge: cap.badge(),
                grant: cap.rights().contains(Rights::GRANT),
                grant_reply: cap.rights().contains(Rights::GRANT_REPLY),
                call,
                blocking,
            };
            endpoint::send(obj(cap.ptr()), t, args);
        }
        CapType::Notification => {
            if cap.rights().contains(Rights::WRITE) {
                notification::signal(obj(cap.ptr()), cap.badge());
            }
            if call {
                ipc::set_reply(t, 0, &[]);
            }
        }
        CapType::Reply => reply::reply(obj(cap.ptr()), t, cap.reply_can_grant()),
        _ => {
            let result = decode(t, slot, cap);
            if crate::preempt::take_restart() {
                t.ctx.syscall_undo();
                return;
            }
            if call || result.is_err() {
                match result {
                    Ok(w) => ipc::set_reply(t, 0, &w.buf[..w.len]),
                    Err(e) => ipc::set_error(t, e),
                }
            }
        }
    }
}

fn reply_via(t: &mut Tcb, cptr: usize) {
    if let Ok((_, cap)) = lookup_cap(t.cspace.cap, cptr)
        && cap.cap_type() == CapType::Reply
        && crate::cluster::local_pa(cap.ptr())
    {
        reply::reply(obj(cap.ptr()), t, cap.reply_can_grant());
    }
}

fn receive(t: &mut Tcb, blocking: bool) {
    let Ok((_, cap)) = lookup_cap(t.cspace.cap, t.ctx.reg(REG_CPTR)) else {
        ipc::set_error(t, Error::InvalidCapability);
        return;
    };
    match cap.cap_type() {
        CapType::Endpoint | CapType::Notification if !crate::cluster::local_pa(cap.ptr()) => {
            ipc::set_error(t, Error::IllegalOperation)
        }
        CapType::Endpoint if cap.rights().contains(Rights::READ) => {
            let reply = match lookup_cap(t.cspace.cap, t.ctx.reg(REG_REPLY)) {
                Ok((_, r)) if r.cap_type() == CapType::Reply && !crate::cluster::local_pa(r.ptr()) => {
                    ipc::set_error(t, Error::IllegalOperation);
                    return;
                }
                Ok((_, r)) if r.cap_type() == CapType::Reply => obj::<Reply>(r.ptr()) as *mut Reply,
                _ => core::ptr::null_mut(),
            };
            endpoint::receive(obj(cap.ptr()), t, reply, blocking);
        }
        CapType::Notification if cap.rights().contains(Rights::READ) => {
            notification::wait(obj(cap.ptr()), t, blocking);
        }
        _ => ipc::set_error(t, Error::InvalidCapability),
    }
}

fn wait(t: &mut Tcb, blocking: bool) {
    match lookup_cap(t.cspace.cap, t.ctx.reg(REG_CPTR)) {
        Ok((_, cap)) if cap.cap_type() == CapType::Notification && !crate::cluster::local_pa(cap.ptr()) => {
            ipc::set_error(t, Error::IllegalOperation)
        }
        Ok((_, cap)) if cap.cap_type() == CapType::Notification && cap.rights().contains(Rights::READ) => {
            notification::wait(obj(cap.ptr()), t, blocking)
        }
        _ => ipc::set_error(t, Error::InvalidCapability),
    }
}

struct Args<'a> {
    t: &'a mut Tcb,
    len: usize,
    extra: usize,
}

impl Args<'_> {
    fn mr(&self, i: usize) -> Result<usize, Error> {
        if i < self.len {
            Ok(ipc::get_mr(self.t, i))
        } else {
            Err(Error::TruncatedMessage)
        }
    }

    fn extra(&self, i: usize) -> Result<(*mut Cte, Cap), Error> {
        if i >= self.extra {
            return Err(Error::TruncatedMessage);
        }
        let buf = self.t.ipc_buffer_ptr().ok_or(Error::TruncatedMessage)?;
        let cptr = unsafe { (*buf).caps_or_badges[i] };
        lookup_cap(self.t.cspace.cap, cptr).map_err(|_| Error::InvalidCapability)
    }

    fn slot_in(&self, root: Cap, index: usize, depth: usize) -> Result<*mut Cte, Error> {
        if root.cap_type() != CapType::CNode {
            return Err(Error::InvalidCapability);
        }
        lookup_exact(root, index, depth)
    }
}

fn restart() -> InvResult {
    Ok(Words::none())
}

fn decode(t: &mut Tcb, slot: *mut Cte, cap: Cap) -> InvResult {
    if cte::drain(true).is_err() {
        return restart();
    }
    let info = ipc::info(t);
    let label = Label::from_word(info.label()).ok_or(Error::IllegalOperation)?;
    let a = Args {
        len: info.length(),
        extra: info.extra_caps(),
        t,
    };
    match cap.cap_type() {
        CapType::Untyped => decode_untyped(a, slot, label),
        CapType::CNode => decode_cnode(a, cap, label),
        CapType::Tcb => decode_tcb(a, obj(cap.ptr()), label),
        CapType::Frame => decode_frame(a, slot, cap, label),
        CapType::PageTable => decode_page_table(a, slot, label),
        CapType::AsidControl => decode_asid_control(a, label),
        CapType::AsidPool => decode_asid_pool(a, cap, label),
        CapType::IrqControl => decode_irq_control(a, slot, label),
        CapType::IrqHandler => decode_irq_handler(a, cap, label),
        CapType::SchedControl => decode_sched_control(a, cap, label),
        CapType::IoPortControl => decode_io_port_control(a, slot, label),
        CapType::IoPort => decode_io_port(a, cap, label),
        CapType::DomainSet => decode_domain_set(a, label),
        CapType::PlatformControl => decode_platform_control(a, label),
        CapType::Timer => decode_timer(a, cap, label),
        CapType::IoSpaceControl => decode_io_space_control(a, slot, label),
        CapType::IoDevice => decode_io_device(a, cap, label),
        CapType::IoPageTable => decode_io_page_table(a, slot, label),
        CapType::Vcpu => decode_vcpu(a, cap, label),
        CapType::SchedContext => decode_sched_context(a, obj(cap.ptr()), label),
        _ => Err(Error::IllegalOperation),
    }
}

fn decode_untyped(a: Args, slot: *mut Cte, label: Label) -> InvResult {
    if label != Label::UntypedRetype {
        return Err(Error::IllegalOperation);
    }
    let ty = ObjectType::from_word(a.mr(0)?).ok_or(Error::InvalidArgument)?;
    let user_bits = a.mr(1)?;
    let (index, depth, offset, count) = (a.mr(2)?, a.mr(3)?, a.mr(4)?, a.mr(5)?);
    let (_, root) = a.extra(0)?;
    let node = if depth == 0 {
        root
    } else {
        let s = a.slot_in(root, index, depth)?;
        unsafe { (*s).cap }
    };
    if node.cap_type() != CapType::CNode {
        return Err(Error::InvalidCapability);
    }
    let slots = 1usize << node.cnode_radix();
    if count == 0 || count > 256 || offset >= slots || offset + count > slots {
        return Err(Error::RangeError);
    }
    let mut dest = [core::ptr::null_mut::<Cte>(); 256];
    for (i, d) in dest.iter_mut().take(count).enumerate() {
        *d = slot_of(&node, offset + i);
    }
    untyped::retype(slot, ty, user_bits, &dest[..count])?;
    cte::verify(slot);
    Ok(Words::none())
}

pub fn derive(slot: *mut Cte, cap: Cap) -> Result<Cap, Error> {
    match cap.cap_type() {
        CapType::Untyped => {
            cte::ensure_no_children(slot)?;
            Ok(cap)
        }
        CapType::Frame => Ok(cap.with_mapping(None, 0)),
        CapType::PageTable | CapType::VSpace if cap.mapping().is_none() => Err(Error::IllegalOperation),
        CapType::IoPageTable if !cap.io_mapped() => Err(Error::IllegalOperation),
        CapType::IrqControl | CapType::IoPortControl | CapType::IoSpaceControl | CapType::Null => {
            Err(Error::IllegalOperation)
        }
        _ => Ok(cap),
    }
}

fn update_data(cap: Cap, data: usize, preserve: bool) -> Result<Cap, Error> {
    match cap.cap_type() {
        CapType::Endpoint | CapType::Notification => {
            if preserve && data != 0 {
                return Err(Error::IllegalOperation);
            }
            if cap.badge() != 0 && data != 0 {
                return Err(Error::InvalidArgument);
            }
            Ok(if data != 0 { cap.with_badge(data) } else { cap })
        }
        CapType::CNode => {
            if data == 0 {
                return Ok(cap);
            }
            let guard_bits = data & 0x3f;
            let guard = data >> 6;
            if guard_bits + cap.cnode_radix() > WORD_BITS || (guard_bits < 58 && guard >> guard_bits != 0) {
                return Err(Error::InvalidArgument);
            }
            Ok(cap.with_guard(guard, guard_bits))
        }
        CapType::SchedControl if data != 0 => {
            let us = u32::try_from(data).map_err(|_| Error::RangeError)?;
            match cap.longest_period_us().is_some_and(|limit| data > limit) {
                true => Err(Error::IllegalOperation),
                false => Ok(cap.with_longest_period(us)),
            }
        }
        _ => Ok(cap),
    }
}

fn kind_of(cap: &Cap) -> CapKind {
    match cap.cap_type() {
        CapType::Null => CapKind::Empty,
        CapType::Untyped => CapKind::Untyped,
        CapType::Endpoint => CapKind::Endpoint,
        CapType::Notification => CapKind::Notification,
        CapType::Reply => CapKind::Reply,
        CapType::CNode => CapKind::CNode,
        CapType::Tcb => CapKind::Tcb,
        CapType::Frame => CapKind::Frame,
        CapType::PageTable => CapKind::PageTable,
        CapType::SchedContext => CapKind::SchedContext,
        CapType::Timer => CapKind::Timer,
        _ => CapKind::Other,
    }
}

fn describe(slot: *mut Cte) -> Words {
    let cap = &mdb::at(slot).cap;
    let mapped = match cap.cap_type() {
        CapType::Frame if !cap.foreign_mapped() => cap.mapping().map_or(0, |m| m.vaddr),
        _ => 0,
    };
    let mut words = Words::one(kind_of(cap) as usize);
    words.push(cap.object_size_bits());
    words.push(mapped);
    let lent = match cap.cap_type() {
        CapType::Reply => obj::<Reply>(cap.ptr()).is_awaited(),
        _ => mdb::has_children(slot),
    };
    words.push(usize::from(lent));
    words
}

struct SlotRange {
    slots: [*mut Cte; MAX_SLOT_RANGE],
    count: usize,
}

impl SlotRange {
    fn find(a: &Args, root: Cap, first: usize, depth: usize, count: usize) -> Result<Self, Error> {
        if count == 0 || count > MAX_SLOT_RANGE || first.checked_add(count).is_none() {
            return Err(Error::RangeError);
        }
        let mut slots = [core::ptr::null_mut(); MAX_SLOT_RANGE];
        for (i, slot) in slots.iter_mut().take(count).enumerate() {
            *slot = a.slot_in(root, first + i, depth)?;
        }
        Ok(Self { slots, count })
    }

    fn slots(&self) -> &[*mut Cte] {
        &self.slots[..self.count]
    }

    fn frames(&self) -> Result<&[*mut Cte], Error> {
        let is_frame = |&slot: &*mut Cte| unsafe { (*slot).cap }.cap_type() == CapType::Frame;
        match self.slots().iter().all(is_frame) {
            true => Ok(self.slots()),
            false => Err(Error::InvalidCapability),
        }
    }
}

fn until_error(count: usize, mut each: impl FnMut(usize) -> Result<(), Error>) -> InvResult {
    for i in 0..count {
        match each(i) {
            Err(e) if i == 0 => return Err(e),
            Err(_) => return Ok(Words::one(i)),
            Ok(()) => {}
        }
    }
    Ok(Words::one(count))
}

fn copy_slot(src: *mut Cte, dest: *mut Cte, rights: Rights) -> Result<(), Error> {
    cte::ensure_empty(dest)?;
    let cap = unsafe { (*src).cap };
    if cap.is_null() {
        return Err(Error::FailedLookup);
    }
    cte::insert(derive(src, cap.with_rights(rights))?, src, dest);
    Ok(())
}

fn decode_slot_range(a: Args, root: Cap, label: Label) -> InvResult {
    let (first, depth, count) = (a.mr(0)?, a.mr(1)?, a.mr(2)?);
    let range = SlotRange::find(&a, root, first, depth, count)?;
    match label {
        Label::CNodeCopyRange => {
            let (src_first, src_depth, rights) = (a.mr(3)?, a.mr(4)?, Rights(a.mr(5)?));
            let (_, src_root) = a.extra(0)?;
            let sources = SlotRange::find(&a, src_root, src_first, src_depth, count)?;
            until_error(count, |i| copy_slot(sources.slots[i], range.slots[i], rights))
        }
        Label::CNodeDeleteRange => {
            for &slot in range.slots() {
                cte::delete(slot);
                cte::verify(slot);
                if cte::drain(true).is_err() {
                    return restart();
                }
            }
            Ok(Words::none())
        }
        Label::CNodeMapFrames => {
            let (vaddr, rights, attrs) = (a.mr(3)?, Rights(a.mr(4)?), a.mr(5)?);
            let (_, vs) = a.extra(0)?;
            let mut at = vaddr;
            let frames = range.frames()?;
            until_error(count, |i| {
                let bytes = 1usize << unsafe { (*frames[i]).cap }.frame_size().bits();
                vspace::map_frame(frames[i], &vs, at, rights, attrs)?;
                at = at.saturating_add(bytes);
                Ok(())
            })
        }
        _ => {
            vspace::unmap_frames(range.frames()?);
            Ok(Words::none())
        }
    }
}

fn decode_cnode(a: Args, root: Cap, label: Label) -> InvResult {
    if matches!(
        label,
        Label::CNodeCopyRange | Label::CNodeDeleteRange | Label::CNodeMapFrames | Label::CNodeUnmapFrames
    ) {
        return decode_slot_range(a, root, label);
    }
    let dest_index = a.mr(0)?;
    let dest_depth = a.mr(1)?;
    let dest = a.slot_in(root, dest_index, dest_depth)?;
    match label {
        Label::CNodeDelete => {
            cte::delete(dest);
            cte::verify(dest);
            if cte::drain(true).is_err() {
                return restart();
            }
            return Ok(Words::none());
        }
        Label::CNodeRevoke => {
            if cte::revoke(dest, true).is_err() {
                return restart();
            }
            cte::verify(dest);
            return Ok(Words::none());
        }
        Label::CNodeRotate => return rotate(&a, dest),
        Label::CNodeDescribe => return Ok(describe(dest)),
        Label::CNodeSameObject => {
            let (one, other) = (&mdb::at(dest).cap, &mdb::at(a.slot_in(root, a.mr(2)?, dest_depth)?).cap);
            let same = !one.is_null() && !other.is_null() && one.same_object_as(other);
            return Ok(Words::one(usize::from(same)));
        }
        _ => {}
    }
    let (src_index, src_depth) = (a.mr(2)?, a.mr(3)?);
    let (_, src_root) = a.extra(0)?;
    let src = a.slot_in(src_root, src_index, src_depth)?;
    if label == Label::CNodeCopy {
        copy_slot(src, dest, Rights(a.mr(4)?))?;
        cte::verify(dest);
        cte::verify(src);
        return Ok(Words::none());
    }
    cte::ensure_empty(dest)?;
    let src_cap = unsafe { (*src).cap };
    if src_cap.is_null() {
        return Err(Error::FailedLookup);
    }
    match label {
        Label::CNodeMint => {
            let rights = Rights(a.mr(4)?);
            let data = a.mr(5)?;
            let new = derive(src, update_data(src_cap.with_rights(rights), data, false)?)?;
            cte::insert(new, src, dest);
        }
        Label::CNodeMove => cte::move_cap(src_cap, src, dest),
        Label::CNodeMutate => {
            let data = a.mr(4)?;
            let new = update_data(src_cap, data, true)?;
            cte::move_cap(new, src, dest);
        }
        _ => return Err(Error::IllegalOperation),
    }
    cte::verify(dest);
    cte::verify(src);
    Ok(Words::none())
}

fn rotate(a: &Args, dest: *mut Cte) -> InvResult {
    let (pivot_index, pivot_depth, pivot_data) = (a.mr(2)?, a.mr(3)?, a.mr(4)?);
    let (src_index, src_depth, src_data) = (a.mr(5)?, a.mr(6)?, a.mr(7)?);
    let (_, pivot_root) = a.extra(0)?;
    let (_, src_root) = a.extra(1)?;
    let pivot = a.slot_in(pivot_root, pivot_index, pivot_depth)?;
    let src = a.slot_in(src_root, src_index, src_depth)?;
    if core::ptr::eq(pivot, src) || core::ptr::eq(pivot, dest) {
        return Err(Error::IllegalOperation);
    }
    if !core::ptr::eq(src, dest) {
        cte::ensure_empty(dest)?;
    }
    let (src_cap, pivot_cap) = unsafe { ((*src).cap, (*pivot).cap) };
    if src_cap.is_null() || pivot_cap.is_null() {
        return Err(Error::FailedLookup);
    }
    let new_src = update_data(src_cap, src_data, true)?;
    let new_pivot = update_data(pivot_cap, pivot_data, true)?;
    if core::ptr::eq(src, dest) {
        cte::swap(new_src, src, new_pivot, pivot);
    } else {
        cte::move_cap(new_pivot, pivot, dest);
        cte::move_cap(new_src, src, pivot);
    }
    for s in [src, pivot, dest] {
        cte::verify(s);
    }
    Ok(Words::none())
}

fn install_slot(dest: &mut Cte, src_slot: *mut Cte, cap: Cap) -> Result<(), Error> {
    let new = derive(src_slot, cap)?;
    cte::delete(dest);
    cte::insert(new, src_slot, dest);
    Ok(())
}

fn set_space(a: &Args, target: &mut Tcb, fault_ep: usize, cspace_data: usize, first: usize) -> Result<(), Error> {
    let (cs_slot, cs) = a.extra(first)?;
    let (vs_slot, vs) = a.extra(first + 1)?;
    if cs.cap_type() != CapType::CNode || vs.cap_type() != CapType::VSpace {
        return Err(Error::InvalidCapability);
    }
    let cs = update_data(cs, cspace_data, false)?;
    target.fault_ep = fault_ep;
    install_slot(&mut target.cspace, cs_slot, cs)?;
    install_slot(&mut target.vspace, vs_slot, vs)?;
    Ok(())
}

fn set_ipc_buffer(target: &mut Tcb, vaddr: usize, frame: Option<(*mut Cte, Cap)>) -> Result<(), Error> {
    match frame {
        Some((slot, cap)) if vaddr != 0 => {
            if cap.cap_type() != CapType::Frame || !vaddr.is_multiple_of(1 << microhx_abi::message::IPC_BUFFER_BITS) {
                return Err(Error::AlignmentError);
            }
            install_slot(&mut target.ipc_frame, slot, cap)?;
        }
        _ => cte::delete(&mut target.ipc_frame),
    }
    target.ipc_buffer = vaddr;
    Ok(())
}

fn decode_tcb(a: Args, target: &mut Tcb, label: Label) -> InvResult {
    crate::smp::stall(target);
    match label {
        Label::TcbConfigure => {
            let (fault_ep, cspace_data, _vspace_data, buffer) = (a.mr(0)?, a.mr(1)?, a.mr(2)?, a.mr(3)?);
            set_space(&a, target, fault_ep, cspace_data, 0)?;
            set_ipc_buffer(target, buffer, a.extra(2).ok())?;
        }
        Label::TcbSetSpace => {
            let (fault_ep, cspace_data) = (a.mr(0)?, a.mr(1)?);
            set_space(&a, target, fault_ep, cspace_data, 0)?;
        }
        Label::TcbSetIpcBuffer => {
            let buffer = a.mr(0)?;
            set_ipc_buffer(target, buffer, a.extra(0).ok())?;
        }
        Label::TcbSetPriority => {
            let (prio, new_mcp) = (a.mr(0)?, a.mr(1)?);
            let limit = a.t.mcp;
            if prio > limit || new_mcp > limit {
                return Err(Error::RangeError);
            }
            target.mcp = new_mcp;
            sched::set_priority(target, prio);
        }
        Label::TcbWriteRegisters => {
            let resume = a.mr(0)? & 1 != 0;
            let count = a.mr(1)?.min(crate::arch::UserContext::FRAME_REGS);
            for i in 0..count {
                let v = a.mr(2 + i)?;
                target.ctx.set_frame_reg(i, v);
            }
            target.ctx.sanitise();
            if resume {
                tcb::resume(target);
            }
        }
        Label::TcbReadRegisters => {
            let count = a.mr(0)?.min(crate::arch::UserContext::FRAME_REGS);
            let mut w = Words::none();
            for i in 0..count {
                w.push(target.ctx.frame_reg(i));
            }
            return Ok(w);
        }
        Label::TcbSetSchedParams => {
            let (prio, new_mcp) = (a.mr(0)?, a.mr(1)?);
            let limit = a.t.mcp;
            if prio > limit || new_mcp > limit {
                return Err(Error::RangeError);
            }
            let (_, sc_cap) = a.extra(0)?;
            if sc_cap.cap_type() != CapType::SchedContext {
                return Err(Error::InvalidCapability);
            }
            let sc = obj::<SchedContext>(sc_cap.ptr());
            let same = core::ptr::eq(target.sc, sc);
            if !same && (!target.sc.is_null() || !sc.tcb.is_null()) {
                return Err(Error::IllegalOperation);
            }
            if !sc_fits(sc, target) {
                return Err(Error::InvalidArgument);
            }
            target.mcp = new_mcp;
            sched::set_priority(target, prio);
            if !same {
                sched_context::bind_tcb(sc, target);
            }
        }
        Label::TcbSetTimeoutEndpoint => target.timeout_ep = a.mr(0)?,
        Label::TcbSetTlsBase => target.set_tls_base(a.mr(0)?),
        Label::TcbSetVectorState => {
            let need = crate::arch::fpu::vector_bytes();
            if need == 0 {
                return Err(Error::IllegalOperation);
            }
            if a.extra == 0 {
                crate::fpu::drop_vector(target);
            } else {
                let (slot, cap) = a.extra(0)?;
                if cap.cap_type() != CapType::Frame || cap.frame_device() || !cap.rights().contains(Rights::WRITE) {
                    return Err(Error::InvalidCapability);
                }
                if (1usize << cap.frame_size().bits()) < need {
                    return Err(Error::RangeError);
                }
                crate::fpu::drop_vector(target);
                install_slot(&mut target.vector, slot, cap)?;
            }
        }
        Label::TcbRedirect => return redirect(&a, target),
        Label::TcbResume => tcb::resume(target),
        Label::TcbSuspend => tcb::suspend(target),
        Label::TcbSetHeld => tcb::set_held(target, a.mr(0)? != 0),
        Label::TcbBindNotification => {
            let (_, n) = a.extra(0)?;
            if n.cap_type() != CapType::Notification || !n.rights().contains(Rights::READ) {
                return Err(Error::InvalidCapability);
            }
            let ntfn = obj::<Notification>(n.ptr());
            if !ntfn.bound.is_null() || !target.bound_ntfn.is_null() {
                return Err(Error::IllegalOperation);
            }
            if !crate::cluster::same(ntfn, target) {
                return Err(Error::InvalidArgument);
            }
            notification::bind(ntfn, target);
        }
        Label::TcbUnbindNotification => {
            if target.bound_ntfn.is_null() {
                return Err(Error::IllegalOperation);
            }
            notification::unbind(unsafe { &mut *target.bound_ntfn });
        }
        _ => return Err(Error::IllegalOperation),
    }
    Ok(Words::none())
}

fn redirect(a: &Args, target: &mut Tcb) -> InvResult {
    use crate::arch::UserContext;
    use microhx_abi::object::redirect::{INTERRUPTED, RESUME, SP_BELOW, STACK_ALIGN};
    const PC: usize = 0;
    const SP: usize = 1;
    const ARG: usize = 2;
    let (flags, pc, sp, arg) = (a.mr(0)?, a.mr(1)?, a.mr(2)?, a.mr(3)?);
    if flags & !(RESUME | SP_BELOW) != 0 {
        return Err(Error::InvalidArgument);
    }
    if core::ptr::eq(target, a.t) || target.state == tcb::State::Inactive {
        return Err(Error::IllegalOperation);
    }
    let new_sp = if flags & SP_BELOW != 0 {
        target.ctx.frame_reg(SP).checked_sub(sp).ok_or(Error::RangeError)? & !(STACK_ALIGN - 1)
    } else {
        sp
    };
    let status = tcb::interruption(target);
    tcb::suspend(target);
    if status == INTERRUPTED {
        ipc::set_error(target, Error::Interrupted);
    }
    let mut w = Words::one(status);
    (0..UserContext::FRAME_REGS).for_each(|i| w.push(target.ctx.frame_reg(i)));
    target.ctx.set_frame_reg(PC, pc);
    target.ctx.set_frame_reg(SP, new_sp);
    target.ctx.set_frame_reg(ARG, arg);
    target.ctx.sanitise();
    if flags & RESUME != 0 {
        tcb::resume(target);
    }
    Ok(w)
}

fn decode_frame(a: Args, slot: *mut Cte, cap: Cap, label: Label) -> InvResult {
    match label {
        Label::FrameMap => {
            let (vaddr, rights, attrs) = (a.mr(0)?, a.mr(1)?, a.mr(2)?);
            let (_, vs) = a.extra(0)?;
            vspace::map_frame(slot, &vs, vaddr, Rights(rights), attrs)?;
            Ok(Words::none())
        }
        Label::FrameUnmap => {
            vspace::unmap_frame(slot);
            Ok(Words::none())
        }
        Label::FrameMapIo => {
            let (iova, rights) = (a.mr(0)?, a.mr(1)?);
            let (_, space) = a.extra(0)?;
            crate::iommu::map_frame(slot, &space, iova, Rights(rights))?;
            Ok(Words::none())
        }
        Label::FrameMapGuest => {
            let (gpa, rights, attrs) = (a.mr(0)?, a.mr(1)?, a.mr(2)?);
            let (_, space) = a.extra(0)?;
            crate::virt::map_frame(slot, &space, gpa, Rights(rights), attrs)?;
            Ok(Words::none())
        }
        Label::FrameGetAddress => Ok(Words::one(cap.ptr())),
        Label::FrameMapReply => {
            let (rights, attrs) = (a.mr(0)?, a.mr(1)?);
            let (_, r) = a.extra(0)?;
            if r.cap_type() != CapType::Reply || !crate::cluster::local_pa(r.ptr()) {
                return Err(Error::InvalidCapability);
            }
            let reply = obj::<Reply>(r.ptr());
            let caller = reply::faulted_caller(reply).ok_or(Error::IllegalOperation)?;
            let addr = crate::fault::pending_vm_address(caller).ok_or(Error::IllegalOperation)?;
            let vaddr = addr & !((1usize << cap.frame_size().bits()) - 1);
            let vs = caller.vspace.cap;
            vspace::map_frame(slot, &vs, vaddr, Rights(rights), attrs)?;
            reply::resume_fault(reply);
            Ok(Words::none())
        }
        _ => Err(Error::IllegalOperation),
    }
}

fn decode_page_table(a: Args, slot: *mut Cte, label: Label) -> InvResult {
    match label {
        Label::PageTableMap => {
            let vaddr = a.mr(0)?;
            let (_, vs) = a.extra(0)?;
            vspace::map_page_table(slot, &vs, vaddr)?;
        }
        Label::PageTableMapGuest => {
            let gpa = a.mr(0)?;
            let (_, space) = a.extra(0)?;
            crate::virt::map_table(slot, &space, gpa)?;
        }
        Label::PageTableUnmap => vspace::unmap_page_table(slot),
        _ => return Err(Error::IllegalOperation),
    }
    Ok(Words::none())
}

fn decode_asid_control(a: Args, label: Label) -> InvResult {
    if label != Label::AsidControlMakePool {
        return Err(Error::IllegalOperation);
    }
    let (index, depth) = (a.mr(0)?, a.mr(1)?);
    let (ut_slot, _) = a.extra(0)?;
    let (_, root) = a.extra(1)?;
    let dest = a.slot_in(root, index, depth)?;
    vspace::make_pool(ut_slot, dest)?;
    Ok(Words::none())
}

fn decode_asid_pool(a: Args, cap: Cap, label: Label) -> InvResult {
    if label != Label::AsidPoolAssign {
        return Err(Error::IllegalOperation);
    }
    let (vs_slot, _) = a.extra(0)?;
    vspace::assign(&cap, vs_slot)?;
    Ok(Words::none())
}

fn decode_irq_control(a: Args, slot: *mut Cte, label: Label) -> InvResult {
    let (irq_num, index, depth) = (a.mr(0)?, a.mr(1)?, a.mr(2)?);
    let (_, root) = a.extra(0)?;
    let dest = a.slot_in(root, index, depth)?;
    match label {
        Label::IrqControlGet => {
            irq::issue_handler(irq_num, slot, dest)?;
            Ok(Words::none())
        }
        Label::IrqControlGetMsi => {
            let (addr, data) = irq::issue_msi(irq_num, a.mr(3).unwrap_or(0), slot, dest)?;
            let mut w = Words::one(addr);
            w.push(data);
            Ok(w)
        }
        _ => Err(Error::IllegalOperation),
    }
}

fn decode_irq_handler(a: Args, cap: Cap, label: Label) -> InvResult {
    match label {
        Label::IrqHandlerAck => irq::ack(cap.irq()),
        Label::IrqHandlerSetNotification => {
            let (_, n) = a.extra(0)?;
            if n.cap_type() != CapType::Notification || !n.rights().contains(Rights::WRITE) {
                return Err(Error::InvalidCapability);
            }
            irq::set_notification(cap.irq(), &n);
        }
        Label::IrqHandlerClear => irq::unset_notification(cap.irq()),
        _ => return Err(Error::IllegalOperation),
    }
    Ok(Words::none())
}

fn sc_fits<T>(sc: &SchedContext, o: *const T) -> bool {
    !sc.configured() || crate::cluster::of_cpu(sc.cpu) == crate::cluster::of_object(o)
}

fn decode_sched_control(a: Args, cap: Cap, label: Label) -> InvResult {
    use microhx_abi::object::{MAX_REFILLS, MIN_BUDGET_US};
    if label == Label::SchedControlIdleTime {
        let idle = crate::time::to_us(crate::trace::idle_ticks(cap.cpu()));
        let mut words = Words::one(idle as usize);
        words.push(crate::time::to_us(crate::time::now()) as usize);
        words.push(crate::sched::others_runnable(cap.cpu()));
        return Ok(words);
    }
    if label == Label::SchedControlEnergy {
        let energy = crate::arch::energy().ok_or(Error::IllegalOperation)?;
        let mut words = Words::one(energy.counter as usize);
        words.push(energy.units_per_joule_bits as usize);
        return Ok(words);
    }
    if label != Label::SchedControlConfigure {
        return Err(Error::IllegalOperation);
    }
    let (budget_us, period_us, extra, badge) = (a.mr(0)?, a.mr(1)?, a.mr(2)?, a.mr(3)?);
    let cluster = crate::cluster::of_cpu(cap.cpu());
    let cpus = match a.mr(4).unwrap_or(0) {
        microhx_abi::object::CLUSTER_CPUS => crate::cluster::cpus_of(cluster),
        cpus => cpus,
    };
    if cpus >> crate::smp::MAX_CPUS != 0 || (cpus != 0 && cpus & 1 << cap.cpu() == 0) {
        return Err(Error::InvalidArgument);
    }
    if cpus & !crate::cluster::cpus_of(cluster) != 0 {
        return Err(Error::InvalidArgument);
    }
    let (_, sc_cap) = a.extra(0)?;
    if sc_cap.cap_type() != CapType::SchedContext {
        return Err(Error::InvalidCapability);
    }
    if budget_us < MIN_BUDGET_US || budget_us > period_us || period_us > 3_600_000_000 || extra > MAX_REFILLS - 2 {
        return Err(Error::RangeError);
    }
    if cap.longest_period_us().is_some_and(|limit| period_us > limit) {
        return Err(Error::RangeError);
    }
    let sc = obj::<SchedContext>(sc_cap.ptr());
    let elsewhere = |p: *const u8| !p.is_null() && crate::cluster::of_object(p) != cluster;
    if elsewhere(sc.tcb as *const u8) || elsewhere(sc.ntfn as *const u8) || elsewhere(sc.reply as *const u8) {
        return Err(Error::InvalidArgument);
    }
    let holder = unsafe { sc.tcb.as_mut() };
    if let Some(t) = &holder {
        crate::smp::stall(t);
    }
    if let Some(t) = unsafe { sc.tcb.as_mut() } {
        sched::dequeue(t);
    }
    sched::forget_sc(sc);
    let budget = crate::time::from_us(budget_us as u64);
    let period = crate::time::from_us(period_us as u64);
    sc.configure(budget, period, extra + 2, badge, cap.cpu(), cpus);
    if let Some(t) = holder {
        sched::admit(t);
    }
    Ok(Words::none())
}

fn decode_sched_context(a: Args, sc: &mut SchedContext, label: Label) -> InvResult {
    match label {
        Label::SchedContextBind => {
            let (_, target) = a.extra(0)?;
            match target.cap_type() {
                CapType::Tcb => {
                    let t = obj::<Tcb>(target.ptr());
                    if !sc.tcb.is_null() || !t.sc.is_null() {
                        return Err(Error::IllegalOperation);
                    }
                    if !sc_fits(sc, t) {
                        return Err(Error::InvalidArgument);
                    }
                    crate::smp::stall(t);
                    sched_context::bind_tcb(sc, t);
                }
                CapType::Notification => {
                    let n = obj::<Notification>(target.ptr());
                    if !sc.ntfn.is_null() || !n.sc.is_null() {
                        return Err(Error::IllegalOperation);
                    }
                    if !sc_fits(sc, n) {
                        return Err(Error::InvalidArgument);
                    }
                    sched_context::bind_notification(sc, n);
                }
                _ => return Err(Error::InvalidCapability),
            }
        }
        Label::SchedContextUnbind => {
            sched_context::unbind_tcb(sc);
            sched_context::unbind_notification(sc);
        }
        Label::SchedContextUnbindObject => {
            let (_, target) = a.extra(0)?;
            match target.cap_type() {
                CapType::Tcb if core::ptr::eq(sc.tcb, obj::<Tcb>(target.ptr())) => sched_context::unbind_tcb(sc),
                CapType::Notification if core::ptr::eq(sc.ntfn, obj::<Notification>(target.ptr())) => {
                    sched_context::unbind_notification(sc)
                }
                _ => return Err(Error::IllegalOperation),
            }
        }
        Label::SchedContextConsumed => {
            crate::sched::sync_consumed();
            let us = crate::time::to_us(sc.consumed);
            sc.consumed = 0;
            return Ok(Words::one(us as usize));
        }
        Label::SchedContextSetAccount => {
            let (_, target) = a.extra(0)?;
            if target.cap_type() != CapType::SchedContext {
                return Err(Error::InvalidCapability);
            }
            crate::sched::sync_consumed();
            sched_context::set_account(sc, obj::<SchedContext>(target.ptr()))?;
        }
        Label::SchedContextTotal => {
            crate::sched::sync_consumed();
            return Ok(Words::one(crate::time::to_us(sc.total) as usize));
        }
        Label::SchedContextYieldTo => {
            let Some(target) = (unsafe { sc.tcb.as_mut() }) else {
                return Err(Error::IllegalOperation);
            };
            if target.priority > a.t.mcp || sc.cpu != crate::smp::cpu_id() {
                return Err(Error::IllegalOperation);
            }
            crate::sched::sync_consumed();
            let us = crate::time::to_us(sc.consumed);
            sc.consumed = 0;
            crate::sched::yield_to(target);
            return Ok(Words::one(us as usize));
        }
        _ => return Err(Error::IllegalOperation),
    }
    Ok(Words::none())
}

fn decode_domain_set(a: Args, label: Label) -> InvResult {
    use crate::domain::DOMAINS;
    use microhx_abi::object::{MAX_DOMAIN_ENTRIES, MIN_BUDGET_US};
    match label {
        Label::DomainSetSet => {
            let domain = a.mr(0)?;
            let (_, target) = a.extra(0)?;
            if target.cap_type() != CapType::Tcb {
                return Err(Error::InvalidCapability);
            }
            if domain >= DOMAINS {
                return Err(Error::InvalidArgument);
            }
            sched::set_domain(obj(target.ptr()), crate::nospec::index(domain, DOMAINS));
        }
        Label::DomainSetSchedule => {
            let n = a.len / 2;
            if n == 0 || !a.len.is_multiple_of(2) || n > MAX_DOMAIN_ENTRIES {
                return Err(Error::InvalidArgument);
            }
            let mut entries = [(0usize, 0u64); MAX_DOMAIN_ENTRIES];
            for (i, e) in entries.iter_mut().take(n).enumerate() {
                let (domain, us) = (a.mr(2 * i)?, a.mr(2 * i + 1)?);
                if domain >= DOMAINS {
                    return Err(Error::InvalidArgument);
                }
                if n > 1 && !(MIN_BUDGET_US..=3_600_000_000).contains(&us) {
                    return Err(Error::RangeError);
                }
                *e = (domain, crate::time::from_us(us as u64));
            }
            crate::domain::configure(&entries[..n]);
        }
        _ => return Err(Error::IllegalOperation),
    }
    Ok(Words::none())
}

fn decode_timer(a: Args, cap: Cap, label: Label) -> InvResult {
    use crate::object::timer::{self, Timer};
    use microhx_abi::object::MIN_TIMER_PERIOD_US;
    if !crate::cluster::local_pa(cap.ptr()) {
        return Err(Error::IllegalOperation);
    }
    let t = obj::<Timer>(cap.ptr());
    match label {
        Label::TimerSetNotification => {
            let (slot, n) = a.extra(0)?;
            if n.cap_type() != CapType::Notification || !n.rights().contains(Rights::WRITE) {
                return Err(Error::InvalidCapability);
            }
            if !crate::cluster::same(obj::<Notification>(n.ptr()), t) {
                return Err(Error::InvalidArgument);
            }
            timer::set_notification(t, slot, derive(slot, n)?);
        }
        Label::TimerArm => {
            let (deadline, period) = (a.mr(0)? as u64, a.mr(1)? as u64);
            if period != 0 && period < crate::time::from_us(MIN_TIMER_PERIOD_US as u64) {
                return Err(Error::RangeError);
            }
            timer::arm(t, deadline, period)?;
        }
        Label::TimerCancel => return Ok(Words::one(timer::cancel(t) as usize)),
        Label::TimerRead => {
            let r = timer::read(t);
            let mut w = Words::one(r.armed as usize);
            w.push(r.deadline as usize);
            w.push(r.expirations as usize);
            return Ok(w);
        }
        _ => return Err(Error::IllegalOperation),
    }
    Ok(Words::none())
}

fn console_cap(d: &crate::drivers::uart::Device) -> Result<Cap, Error> {
    use microhx_abi::object::console;
    if d.kind == console::NS16550_PORT {
        let last = d.address + console::NS16550_PORTS - 1;
        return Ok(Cap::io_port(d.address as u16, last as u16));
    }
    if crate::mem::kspace::kernel_devices_on_page(d.address) != 1 {
        return Err(Error::IllegalOperation);
    }
    let page = crate::mem::align_down(d.address, crate::mem::PAGE_SIZE);
    Ok(Cap::untyped(
        page,
        crate::mem::PAGE_SIZE.trailing_zeros() as usize,
        true,
    ))
}

fn release_console(a: Args) -> InvResult {
    let (index, depth) = (a.mr(0)?, a.mr(1)?);
    let (_, root) = a.extra(0)?;
    let dest = a.slot_in(root, index, depth)?;
    cte::ensure_empty(dest)?;
    let device = crate::console::device().ok_or(Error::IllegalOperation)?;
    let cap = console_cap(&device)?;
    if crate::gdb::enabled() {
        return Err(Error::IllegalOperation);
    }
    crate::kprintln!("microhx: console handed over to '{}'", a.t.name());
    crate::console::release()?;
    cte::insert_original(cap, dest);
    let mut w = Words::one(device.kind);
    w.push(device.address);
    w.push(device.shift as usize);
    w.push(device.wide as usize);
    Ok(w)
}

fn decode_platform_control(a: Args, label: Label) -> InvResult {
    let t = &*a.t;
    let failure = match label {
        Label::PlatformControlReleaseConsole => return release_console(a),
        Label::PlatformControlReleaseScreen => {
            crate::kprintln!("microhx: screen handed over to user space");
            crate::log::release_screen();
            return Ok(Words::none());
        }
        Label::PlatformControlReset => {
            crate::kprintln!("microhx: reset requested by '{}'", t.name());
            crate::arch::platform::reset()
        }
        Label::PlatformControlPowerOff => {
            crate::kprintln!("microhx: power off requested by '{}'", t.name());
            crate::arch::platform::power_off()
        }
        _ => Error::IllegalOperation,
    };
    Err(failure)
}

fn decode_io_port_control(a: Args, slot: *mut Cte, label: Label) -> InvResult {
    if label != Label::IoPortControlIssue {
        return Err(Error::IllegalOperation);
    }
    let (first, last, index, depth) = (a.mr(0)?, a.mr(1)?, a.mr(2)?, a.mr(3)?);
    if first > 0xffff || last > 0xffff {
        return Err(Error::RangeError);
    }
    let (_, root) = a.extra(0)?;
    let dest = a.slot_in(root, index, depth)?;
    ioport::issue(first as u16, last as u16, slot, dest)?;
    Ok(Words::none())
}

fn decode_vcpu(a: Args, cap: Cap, label: Label) -> InvResult {
    match label {
        Label::VcpuSetSpace => {
            let (_, space) = a.extra(0)?;
            crate::virt::set_space(&cap, &space)?;
            Ok(Words::none())
        }
        Label::VcpuWriteRegisters => {
            let first = a.mr(0)?;
            let n = a.len.checked_sub(1).ok_or(Error::TruncatedMessage)?;
            let mut values = [0usize; microhx_abi::object::vcpu::REGS];
            if n > values.len() {
                return Err(Error::RangeError);
            }
            for (i, v) in values[..n].iter_mut().enumerate() {
                *v = a.mr(1 + i)?;
            }
            crate::virt::write_registers(&cap, first, &values[..n])?;
            Ok(Words::none())
        }
        Label::VcpuReadRegisters => {
            let (first, count) = (a.mr(0)?, a.mr(1)?);
            if count == 0 || count > 4 {
                return Err(Error::RangeError);
            }
            let mut w = Words::one(crate::virt::read_register(&cap, first)?);
            for i in 1..count {
                w.push(crate::virt::read_register(
                    &cap,
                    first.checked_add(i).ok_or(Error::RangeError)?,
                )?);
            }
            Ok(w)
        }
        Label::VcpuRun => {
            let e = crate::virt::exit_words(crate::virt::run(&cap)?);
            let mut w = Words::one(e[0]);
            e[1..].iter().for_each(|&x| w.push(x));
            Ok(w)
        }
        _ => Err(Error::IllegalOperation),
    }
}

fn decode_io_space_control(a: Args, slot: *mut Cte, label: Label) -> InvResult {
    match label {
        Label::IoSpaceControlIssue => {
            let (device, index, depth) = (a.mr(0)?, a.mr(1)?, a.mr(2)?);
            let (_, root) = a.extra(0)?;
            let dest = a.slot_in(root, index, depth)?;
            crate::iommu::issue(device, slot, dest)?;
            Ok(Words::none())
        }
        Label::IoSpaceControlFault => match crate::iommu::fault()? {
            Some(f) => {
                let mut w = Words::one(f[0]);
                w.push(f[1]);
                w.push(f[2]);
                Ok(w)
            }
            None => Ok(Words::none()),
        },
        _ => Err(Error::IllegalOperation),
    }
}

fn decode_io_device(a: Args, cap: Cap, label: Label) -> InvResult {
    match label {
        Label::IoDeviceAttach => {
            let (_, space) = a.extra(0)?;
            crate::iommu::attach(&cap, &space)?;
        }
        Label::IoDeviceDetach => crate::iommu::detach(cap.io_device_id()),
        _ => return Err(Error::IllegalOperation),
    }
    Ok(Words::none())
}

fn decode_io_page_table(a: Args, slot: *mut Cte, label: Label) -> InvResult {
    match label {
        Label::IoPageTableMap => {
            let iova = a.mr(0)?;
            let (_, space) = a.extra(0)?;
            crate::iommu::map_table(slot, &space, iova)?;
        }
        Label::IoPageTableUnmap => crate::iommu::unmap_table(slot),
        _ => return Err(Error::IllegalOperation),
    }
    Ok(Words::none())
}

fn decode_io_port(a: Args, cap: Cap, label: Label) -> InvResult {
    let port = a.mr(0)?;
    match label {
        Label::IoPortIn8 => ioport::read(&cap, port, 1).map(Words::one),
        Label::IoPortIn16 => ioport::read(&cap, port, 2).map(Words::one),
        Label::IoPortIn32 => ioport::read(&cap, port, 4).map(Words::one),
        Label::IoPortOut8 => ioport::write(&cap, port, 1, a.mr(1)?).map(|_| Words::none()),
        Label::IoPortOut16 => ioport::write(&cap, port, 2, a.mr(1)?).map(|_| Words::none()),
        Label::IoPortOut32 => ioport::write(&cap, port, 4, a.mr(1)?).map(|_| Words::none()),
        _ => Err(Error::IllegalOperation),
    }
}
