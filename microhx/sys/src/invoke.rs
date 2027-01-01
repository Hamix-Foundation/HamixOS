use microhx_abi::{CPtr, CapKind, Error, Label, MessageInfo, ObjectType, Rights};

use crate::{Msg, call, ipc_buffer};

fn invoke(cap: CPtr, label: Label, args: &[usize], caps: &[CPtr]) -> Result<Msg, Error> {
    if args.len() > 4 || !caps.is_empty() {
        let buf = ipc_buffer();
        for (i, &a) in args.iter().enumerate().skip(4) {
            buf.msg[i] = a;
        }
        for (i, &c) in caps.iter().enumerate() {
            buf.caps_or_badges[i] = c;
        }
    }
    let mut mr = [0; 4];
    for (i, &a) in args.iter().take(4).enumerate() {
        mr[i] = a;
    }
    let msg = Msg {
        info: MessageInfo::new(label as usize, 0, caps.len(), args.len()),
        badge: 0,
        mr,
    };
    let r = call(cap, &msg);
    match r.label() {
        0 => Ok(r),
        e => Err(Error::from_word(e)),
    }
}

fn unit(r: Result<Msg, Error>) -> Result<(), Error> {
    r.map(|_| ())
}

pub fn untyped_retype(
    ut: CPtr,
    ty: ObjectType,
    size_bits: usize,
    root: CPtr,
    node_index: usize,
    node_depth: usize,
    offset: usize,
    count: usize,
) -> Result<(), Error> {
    unit(invoke(
        ut,
        Label::UntypedRetype,
        &[ty as usize, size_bits, node_index, node_depth, offset, count],
        &[root],
    ))
}

pub fn cnode_copy(
    root: CPtr,
    dest: usize,
    depth: usize,
    src_root: CPtr,
    src: usize,
    src_depth: usize,
    rights: Rights,
) -> Result<(), Error> {
    unit(invoke(
        root,
        Label::CNodeCopy,
        &[dest, depth, src, src_depth, rights.0],
        &[src_root],
    ))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SlotRange {
    pub root: CPtr,
    pub first: CPtr,
    pub depth: usize,
    pub count: usize,
}

pub fn cnode_copy_range(
    dest: SlotRange,
    src_root: CPtr,
    src_first: CPtr,
    src_depth: usize,
    rights: Rights,
) -> Result<usize, Error> {
    let words = [dest.first, dest.depth, dest.count, src_first, src_depth, rights.0];
    invoke(dest.root, Label::CNodeCopyRange, &words, &[src_root]).map(|m| m.mr[0])
}

pub fn cnode_delete_range(slots: SlotRange) -> Result<(), Error> {
    let words = [slots.first, slots.depth, slots.count];
    unit(invoke(slots.root, Label::CNodeDeleteRange, &words, &[]))
}

pub fn cnode_map_frames(
    frames: SlotRange,
    vspace: CPtr,
    vaddr: usize,
    rights: Rights,
    attrs: usize,
) -> Result<usize, Error> {
    let words = [frames.first, frames.depth, frames.count, vaddr, rights.0, attrs];
    invoke(frames.root, Label::CNodeMapFrames, &words, &[vspace]).map(|m| m.mr[0])
}

pub fn cnode_unmap_frames(frames: SlotRange) -> Result<(), Error> {
    let words = [frames.first, frames.depth, frames.count];
    unit(invoke(frames.root, Label::CNodeUnmapFrames, &words, &[]))
}

pub fn cnode_mint(
    root: CPtr,
    dest: usize,
    depth: usize,
    src_root: CPtr,
    src: usize,
    src_depth: usize,
    rights: Rights,
    badge: usize,
) -> Result<(), Error> {
    unit(invoke(
        root,
        Label::CNodeMint,
        &[dest, depth, src, src_depth, rights.0, badge],
        &[src_root],
    ))
}

pub fn cnode_move(
    root: CPtr,
    dest: usize,
    depth: usize,
    src_root: CPtr,
    src: usize,
    src_depth: usize,
) -> Result<(), Error> {
    unit(invoke(
        root,
        Label::CNodeMove,
        &[dest, depth, src, src_depth],
        &[src_root],
    ))
}

pub fn cnode_mutate(
    root: CPtr,
    dest: usize,
    depth: usize,
    src_root: CPtr,
    src: usize,
    src_depth: usize,
    data: usize,
) -> Result<(), Error> {
    unit(invoke(
        root,
        Label::CNodeMutate,
        &[dest, depth, src, src_depth, data],
        &[src_root],
    ))
}

pub fn cnode_rotate(
    root: CPtr,
    dest: usize,
    depth: usize,
    pivot_root: CPtr,
    pivot: usize,
    pivot_depth: usize,
    pivot_data: usize,
    src_root: CPtr,
    src: usize,
    src_depth: usize,
    src_data: usize,
) -> Result<(), Error> {
    unit(invoke(
        root,
        Label::CNodeRotate,
        &[dest, depth, pivot, pivot_depth, pivot_data, src, src_depth, src_data],
        &[pivot_root, src_root],
    ))
}

pub fn cnode_swap(root: CPtr, a: usize, b: usize, depth: usize) -> Result<(), Error> {
    cnode_rotate(root, a, depth, root, b, depth, 0, root, a, depth, 0)
}

pub fn cnode_delete(root: CPtr, index: usize, depth: usize) -> Result<(), Error> {
    unit(invoke(root, Label::CNodeDelete, &[index, depth], &[]))
}

pub fn cnode_revoke(root: CPtr, index: usize, depth: usize) -> Result<(), Error> {
    unit(invoke(root, Label::CNodeRevoke, &[index, depth], &[]))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CapDescription {
    pub kind: CapKind,
    pub size_bits: usize,
    pub mapped_at: Option<usize>,
    pub lent: bool,
}

pub fn cnode_describe(root: CPtr, index: usize, depth: usize) -> Result<CapDescription, Error> {
    let answer = invoke(root, Label::CNodeDescribe, &[index, depth], &[])?;
    Ok(CapDescription {
        kind: CapKind::from_word(answer.mr[0]),
        size_bits: answer.mr[1],
        mapped_at: (answer.mr[2] != 0).then_some(answer.mr[2]),
        lent: answer.mr[3] != 0,
    })
}

pub fn cnode_same_object(root: CPtr, one: usize, other: usize, depth: usize) -> Result<bool, Error> {
    let answer = invoke(root, Label::CNodeSameObject, &[one, depth, other], &[])?;
    Ok(answer.mr[0] != 0)
}

pub fn tcb_configure(
    tcb: CPtr,
    fault_ep: CPtr,
    cspace: CPtr,
    vspace: CPtr,
    buffer: usize,
    buffer_frame: CPtr,
) -> Result<(), Error> {
    unit(invoke(
        tcb,
        Label::TcbConfigure,
        &[fault_ep, 0, 0, buffer],
        &[cspace, vspace, buffer_frame],
    ))
}

pub fn tcb_set_space(tcb: CPtr, fault_ep: CPtr, cspace: CPtr, vspace: CPtr) -> Result<(), Error> {
    unit(invoke(tcb, Label::TcbSetSpace, &[fault_ep, 0], &[cspace, vspace]))
}

pub fn tcb_set_priority(tcb: CPtr, prio: usize, mcp: usize) -> Result<(), Error> {
    unit(invoke(tcb, Label::TcbSetPriority, &[prio, mcp], &[]))
}

pub fn tcb_write_registers(tcb: CPtr, resume: bool, regs: &[usize]) -> Result<(), Error> {
    let mut args = [0usize; 2 + MAX_FRAME_REGS];
    args[0] = resume as usize;
    args[1] = regs.len();
    args[2..2 + regs.len()].copy_from_slice(regs);
    unit(invoke(tcb, Label::TcbWriteRegisters, &args[..2 + regs.len()], &[]))
}

pub fn tcb_read_registers(tcb: CPtr, count: usize) -> Result<Msg, Error> {
    invoke(tcb, Label::TcbReadRegisters, &[count], &[])
}

pub fn tcb_set_vector_state(tcb: CPtr, frame: Option<CPtr>) -> Result<(), Error> {
    match frame {
        Some(f) => unit(invoke(tcb, Label::TcbSetVectorState, &[], &[f])),
        None => unit(invoke(tcb, Label::TcbSetVectorState, &[], &[])),
    }
}

pub fn tcb_set_tls_base(tcb: CPtr, base: usize) -> Result<(), Error> {
    unit(invoke(tcb, Label::TcbSetTlsBase, &[base], &[]))
}

pub fn tcb_set_sched_params(tcb: CPtr, prio: usize, mcp: usize, sc: CPtr) -> Result<(), Error> {
    unit(invoke(tcb, Label::TcbSetSchedParams, &[prio, mcp], &[sc]))
}

pub fn tcb_set_timeout_endpoint(tcb: CPtr, ep: CPtr) -> Result<(), Error> {
    unit(invoke(tcb, Label::TcbSetTimeoutEndpoint, &[ep], &[]))
}

pub fn sched_control_configure(
    control: CPtr,
    sc: CPtr,
    budget_us: usize,
    period_us: usize,
    extra_refills: usize,
    badge: usize,
) -> Result<(), Error> {
    unit(invoke(
        control,
        Label::SchedControlConfigure,
        &[budget_us, period_us, extra_refills, badge],
        &[sc],
    ))
}

pub fn sched_control_configure_on(
    control: CPtr,
    sc: CPtr,
    budget_us: usize,
    period_us: usize,
    extra_refills: usize,
    badge: usize,
    cpus: usize,
) -> Result<(), Error> {
    unit(invoke(
        control,
        Label::SchedControlConfigure,
        &[budget_us, period_us, extra_refills, badge, cpus],
        &[sc],
    ))
}

pub fn sched_context_bind(sc: CPtr, object: CPtr) -> Result<(), Error> {
    unit(invoke(sc, Label::SchedContextBind, &[], &[object]))
}

pub fn sched_context_unbind(sc: CPtr) -> Result<(), Error> {
    unit(invoke(sc, Label::SchedContextUnbind, &[], &[]))
}

pub fn sched_context_unbind_object(sc: CPtr, object: CPtr) -> Result<(), Error> {
    unit(invoke(sc, Label::SchedContextUnbindObject, &[], &[object]))
}

pub fn sched_context_consumed(sc: CPtr) -> Result<usize, Error> {
    invoke(sc, Label::SchedContextConsumed, &[], &[]).map(|m| m.mr[0])
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CpuUse {
    pub idle_us: usize,
    pub uptime_us: usize,
    pub others_runnable: usize,
}

pub fn sched_control_cpu_use(control: CPtr) -> Result<CpuUse, Error> {
    invoke(control, Label::SchedControlIdleTime, &[], &[]).map(|m| CpuUse {
        idle_us: m.mr[0],
        uptime_us: m.mr[1],
        others_runnable: m.mr[2],
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Energy {
    pub counter: u32,
    pub units_per_joule_bits: u32,
}

pub fn sched_control_energy(control: CPtr) -> Result<Energy, Error> {
    invoke(control, Label::SchedControlEnergy, &[], &[]).map(|m| Energy {
        counter: m.mr[0] as u32,
        units_per_joule_bits: m.mr[1] as u32,
    })
}

pub fn sched_context_total(sc: CPtr) -> Result<usize, Error> {
    invoke(sc, Label::SchedContextTotal, &[], &[]).map(|m| m.mr[0])
}

pub fn sched_context_set_account(sc: CPtr, account: CPtr) -> Result<(), Error> {
    unit(invoke(sc, Label::SchedContextSetAccount, &[], &[account]))
}

pub fn sched_context_yield_to(sc: CPtr) -> Result<usize, Error> {
    invoke(sc, Label::SchedContextYieldTo, &[], &[]).map(|m| m.mr[0])
}

pub fn tcb_resume(tcb: CPtr) -> Result<(), Error> {
    unit(invoke(tcb, Label::TcbResume, &[], &[]))
}

pub fn tcb_suspend(tcb: CPtr) -> Result<(), Error> {
    unit(invoke(tcb, Label::TcbSuspend, &[], &[]))
}

pub fn tcb_set_held(tcb: CPtr, held: bool) -> Result<(), Error> {
    unit(invoke(tcb, Label::TcbSetHeld, &[usize::from(held)], &[]))
}

pub fn tcb_bind_notification(tcb: CPtr, ntfn: CPtr) -> Result<(), Error> {
    unit(invoke(tcb, Label::TcbBindNotification, &[], &[ntfn]))
}

pub fn tcb_unbind_notification(tcb: CPtr) -> Result<(), Error> {
    unit(invoke(tcb, Label::TcbUnbindNotification, &[], &[]))
}

pub fn frame_map(frame: CPtr, vspace: CPtr, vaddr: usize, rights: Rights, attrs: usize) -> Result<(), Error> {
    unit(invoke(frame, Label::FrameMap, &[vaddr, rights.0, attrs], &[vspace]))
}

pub fn frame_unmap(frame: CPtr) -> Result<(), Error> {
    unit(invoke(frame, Label::FrameUnmap, &[], &[]))
}

pub fn frame_address(frame: CPtr) -> Result<usize, Error> {
    invoke(frame, Label::FrameGetAddress, &[], &[]).map(|m| m.mr[0])
}

pub fn page_table_map(pt: CPtr, vspace: CPtr, vaddr: usize) -> Result<(), Error> {
    unit(invoke(pt, Label::PageTableMap, &[vaddr], &[vspace]))
}

pub fn asid_pool_assign(pool: CPtr, vspace: CPtr) -> Result<(), Error> {
    unit(invoke(pool, Label::AsidPoolAssign, &[], &[vspace]))
}

pub fn domain_set_set(domain_set: CPtr, domain: usize, tcb: CPtr) -> Result<(), Error> {
    unit(invoke(domain_set, Label::DomainSetSet, &[domain], &[tcb]))
}

pub fn domain_set_schedule(domain_set: CPtr, entries: &[(usize, usize)]) -> Result<(), Error> {
    let mut words = [0usize; 2 * microhx_abi::object::MAX_DOMAIN_ENTRIES + 2];
    let n = entries.len().min(microhx_abi::object::MAX_DOMAIN_ENTRIES + 1);
    for (i, &(domain, us)) in entries.iter().take(n).enumerate() {
        words[2 * i] = domain;
        words[2 * i + 1] = us;
    }
    unit(invoke(domain_set, Label::DomainSetSchedule, &words[..2 * n], &[]))
}

pub fn io_port_control_issue(
    control: CPtr,
    first: u16,
    last: u16,
    root: CPtr,
    index: usize,
    depth: usize,
) -> Result<(), Error> {
    unit(invoke(
        control,
        Label::IoPortControlIssue,
        &[first as usize, last as usize, index, depth],
        &[root],
    ))
}

pub fn io_port_in8(cap: CPtr, port: u16) -> Result<u8, Error> {
    invoke(cap, Label::IoPortIn8, &[port as usize], &[]).map(|m| m.mr[0] as u8)
}

pub fn io_port_in16(cap: CPtr, port: u16) -> Result<u16, Error> {
    invoke(cap, Label::IoPortIn16, &[port as usize], &[]).map(|m| m.mr[0] as u16)
}

pub fn io_port_in32(cap: CPtr, port: u16) -> Result<u32, Error> {
    invoke(cap, Label::IoPortIn32, &[port as usize], &[]).map(|m| m.mr[0] as u32)
}

pub fn io_port_out8(cap: CPtr, port: u16, v: u8) -> Result<(), Error> {
    unit(invoke(cap, Label::IoPortOut8, &[port as usize, v as usize], &[]))
}

pub fn io_port_out16(cap: CPtr, port: u16, v: u16) -> Result<(), Error> {
    unit(invoke(cap, Label::IoPortOut16, &[port as usize, v as usize], &[]))
}

pub fn io_port_out32(cap: CPtr, port: u16, v: u32) -> Result<(), Error> {
    unit(invoke(cap, Label::IoPortOut32, &[port as usize, v as usize], &[]))
}

pub fn irq_control_get(control: CPtr, irq: usize, root: CPtr, index: usize, depth: usize) -> Result<(), Error> {
    unit(invoke(control, Label::IrqControlGet, &[irq, index, depth], &[root]))
}

pub fn irq_control_get_msi(
    control: CPtr,
    irq: usize,
    device: usize,
    root: CPtr,
    index: usize,
    depth: usize,
) -> Result<(usize, usize), Error> {
    invoke(control, Label::IrqControlGetMsi, &[irq, index, depth, device], &[root]).map(|m| (m.mr[0], m.mr[1]))
}

pub fn irq_handler_set_notification(handler: CPtr, ntfn: CPtr) -> Result<(), Error> {
    unit(invoke(handler, Label::IrqHandlerSetNotification, &[], &[ntfn]))
}

pub fn irq_handler_ack(handler: CPtr) -> Result<(), Error> {
    unit(invoke(handler, Label::IrqHandlerAck, &[], &[]))
}

pub fn irq_handler_clear(handler: CPtr) -> Result<(), Error> {
    unit(invoke(handler, Label::IrqHandlerClear, &[], &[]))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IoFault {
    pub device: usize,
    pub address: usize,
    pub flags: usize,
}

pub fn io_space_control_issue(
    control: CPtr,
    device: usize,
    root: CPtr,
    index: usize,
    depth: usize,
) -> Result<(), Error> {
    unit(invoke(
        control,
        Label::IoSpaceControlIssue,
        &[device, index, depth],
        &[root],
    ))
}

pub fn io_space_control_fault(control: CPtr) -> Result<Option<IoFault>, Error> {
    let r = invoke(control, Label::IoSpaceControlFault, &[], &[])?;
    Ok((r.info.length() == 3).then_some(IoFault {
        device: r.mr[0],
        address: r.mr[1],
        flags: r.mr[2],
    }))
}

pub fn io_device_attach(device: CPtr, space: CPtr) -> Result<(), Error> {
    unit(invoke(device, Label::IoDeviceAttach, &[], &[space]))
}

pub fn io_device_detach(device: CPtr) -> Result<(), Error> {
    unit(invoke(device, Label::IoDeviceDetach, &[], &[]))
}

pub fn io_page_table_map(pt: CPtr, space: CPtr, iova: usize) -> Result<(), Error> {
    unit(invoke(pt, Label::IoPageTableMap, &[iova], &[space]))
}

pub fn io_page_table_unmap(pt: CPtr) -> Result<(), Error> {
    unit(invoke(pt, Label::IoPageTableUnmap, &[], &[]))
}

pub fn frame_map_io(frame: CPtr, space: CPtr, iova: usize, rights: Rights) -> Result<(), Error> {
    unit(invoke(frame, Label::FrameMapIo, &[iova, rights.0], &[space]))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VcpuExit {
    pub reason: usize,
    pub a: usize,
    pub b: usize,
    pub pc: usize,
}

pub fn vcpu_set_space(vcpu: CPtr, space: CPtr) -> Result<(), Error> {
    unit(invoke(vcpu, Label::VcpuSetSpace, &[], &[space]))
}

pub fn vcpu_write_registers(vcpu: CPtr, first: usize, values: &[usize]) -> Result<(), Error> {
    let mut args = [0usize; 1 + microhx_abi::object::vcpu::REGS];
    if values.len() >= args.len() {
        return Err(Error::RangeError);
    }
    args[0] = first;
    args[1..=values.len()].copy_from_slice(values);
    unit(invoke(vcpu, Label::VcpuWriteRegisters, &args[..=values.len()], &[]))
}

pub fn vcpu_read_registers(vcpu: CPtr, first: usize, count: usize) -> Result<[usize; 4], Error> {
    invoke(vcpu, Label::VcpuReadRegisters, &[first, count], &[]).map(|m| m.mr)
}

pub fn vcpu_run(vcpu: CPtr) -> Result<VcpuExit, Error> {
    invoke(vcpu, Label::VcpuRun, &[], &[]).map(|m| VcpuExit {
        reason: m.mr[0],
        a: m.mr[1],
        b: m.mr[2],
        pc: m.mr[3],
    })
}

pub fn page_table_map_guest(pt: CPtr, space: CPtr, gpa: usize) -> Result<(), Error> {
    unit(invoke(pt, Label::PageTableMapGuest, &[gpa], &[space]))
}

pub fn frame_map_guest(frame: CPtr, space: CPtr, gpa: usize, rights: Rights, attrs: usize) -> Result<(), Error> {
    unit(invoke(frame, Label::FrameMapGuest, &[gpa, rights.0, attrs], &[space]))
}

pub fn platform_control_reset(control: CPtr) -> Error {
    invoke(control, Label::PlatformControlReset, &[], &[]).map_or_else(|e| e, |_| Error::Ok)
}

pub fn platform_control_power_off(control: CPtr) -> Error {
    invoke(control, Label::PlatformControlPowerOff, &[], &[]).map_or_else(|e| e, |_| Error::Ok)
}

pub const MAX_FRAME_REGS: usize = 64;

pub struct Redirected {
    pub status: usize,
    pub regs: [usize; MAX_FRAME_REGS],
    pub count: usize,
}

impl Redirected {
    pub fn regs(&self) -> &[usize] {
        &self.regs[..self.count]
    }
}

pub fn tcb_redirect(tcb: CPtr, flags: usize, pc: usize, sp: usize, arg: usize) -> Result<Redirected, Error> {
    let r = invoke(tcb, Label::TcbRedirect, &[flags, pc, sp, arg], &[])?;
    let len = r.info.length().clamp(1, MAX_FRAME_REGS + 1);
    let word = |i: usize| if i < 4 { r.mr[i] } else { ipc_buffer().msg[i] };
    let mut regs = [0; MAX_FRAME_REGS];
    (1..len).for_each(|i| regs[i - 1] = word(i));
    Ok(Redirected {
        status: r.mr[0],
        regs,
        count: len - 1,
    })
}

pub fn timer_set_notification(timer: CPtr, ntfn: CPtr) -> Result<(), Error> {
    unit(invoke(timer, Label::TimerSetNotification, &[], &[ntfn]))
}

pub fn timer_arm(timer: CPtr, deadline: u64, period: u64) -> Result<(), Error> {
    unit(invoke(
        timer,
        Label::TimerArm,
        &[deadline as usize, period as usize],
        &[],
    ))
}

pub fn timer_cancel(timer: CPtr) -> Result<bool, Error> {
    invoke(timer, Label::TimerCancel, &[], &[]).map(|r| r.mr[0] != 0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimerState {
    pub armed: bool,
    pub deadline: u64,
    pub expirations: u64,
}

pub fn timer_read(timer: CPtr) -> Result<TimerState, Error> {
    invoke(timer, Label::TimerRead, &[], &[]).map(|r| TimerState {
        armed: r.mr[0] != 0,
        deadline: r.mr[1] as u64,
        expirations: r.mr[2] as u64,
    })
}

pub fn frame_map_reply(frame: CPtr, reply: CPtr, rights: Rights, attrs: usize) -> Result<(), Error> {
    unit(invoke(frame, Label::FrameMapReply, &[rights.0, attrs], &[reply]))
}

pub fn platform_control_release_screen(control: CPtr) -> Result<(), Error> {
    unit(invoke(control, Label::PlatformControlReleaseScreen, &[], &[]))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConsoleDevice {
    pub kind: usize,
    pub address: usize,
    pub shift: u32,
    pub wide: bool,
}

pub fn platform_control_release_console(
    control: CPtr,
    root: CPtr,
    index: usize,
    depth: usize,
) -> Result<ConsoleDevice, Error> {
    invoke(control, Label::PlatformControlReleaseConsole, &[index, depth], &[root]).map(|r| ConsoleDevice {
        kind: r.mr[0],
        address: r.mr[1],
        shift: r.mr[2] as u32,
        wide: r.mr[3] != 0,
    })
}
