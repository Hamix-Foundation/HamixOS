use microhx_abi::message::{MSG_MAX_LENGTH, window_depth, window_slots};
use microhx_abi::syscall::{MSG_REGS_IN_CPU, REG_CPTR, REG_INFO, REG_MR0};
use microhx_abi::{Error, MessageInfo};

use crate::cap::lookup::{lookup_cap, lookup_exact};
use crate::cap::{CapType, cte};
use crate::object::tcb::Tcb;

pub fn get_mr(t: &Tcb, i: usize) -> usize {
    if i < MSG_REGS_IN_CPU {
        t.ctx.reg(REG_MR0 + i)
    } else {
        t.ipc_buffer_ptr()
            .map_or(0, |b| unsafe { (*b).msg[crate::nospec::index(i, (*b).msg.len())] })
    }
}

pub fn set_mr(t: &mut Tcb, i: usize, v: usize) -> bool {
    if i < MSG_REGS_IN_CPU {
        t.ctx.set_reg(REG_MR0 + i, v);
        true
    } else if let Some(b) = t.ipc_buffer_ptr() {
        unsafe { (*b).msg[crate::nospec::index(i, (*b).msg.len())] = v };
        true
    } else {
        false
    }
}

pub fn info(t: &Tcb) -> MessageInfo {
    MessageInfo(t.ctx.reg(REG_INFO))
}

pub fn set_reply(t: &mut Tcb, label: usize, words: &[usize]) {
    let mut n = 0;
    for (i, &w) in words.iter().enumerate() {
        if !set_mr(t, i, w) {
            break;
        }
        n = i + 1;
    }
    t.ctx.set_reg(REG_INFO, MessageInfo::new(label, 0, 0, n).0);
}

pub fn set_error(t: &mut Tcb, e: Error) {
    set_reply(t, e as usize, &[]);
}

pub fn set_nothing(t: &mut Tcb) {
    t.ctx.set_reg(REG_CPTR, 0);
    t.ctx.set_reg(REG_INFO, 0);
}

pub fn set_signal(t: &mut Tcb, badge: usize) {
    t.ctx.set_reg(REG_CPTR, badge);
    t.ctx.set_reg(REG_INFO, 0);
}

pub fn transfer(sender: &mut Tcb, receiver: &mut Tcb, badge: usize, grant: bool, via: usize) {
    if sender.in_fault {
        for (i, &w) in sender.fault_msg[..sender.fault_len].iter().enumerate() {
            set_mr(receiver, i, w);
        }
        receiver.ctx.set_reg(REG_CPTR, badge);
        receiver
            .ctx
            .set_reg(REG_INFO, MessageInfo::new(sender.fault_label, 0, 0, sender.fault_len).0);
        return;
    }
    let info = info(sender);
    let has_buffers = sender.ipc_buffer_ptr().is_some() && receiver.ipc_buffer_ptr().is_some();
    let max = if has_buffers { MSG_MAX_LENGTH } else { MSG_REGS_IN_CPU };
    let len = info.length().min(max);
    for i in 0..len {
        let v = get_mr(sender, i);
        set_mr(receiver, i, v);
    }
    let (extra, unwrapped) = if info.extra_caps() > 0 && has_buffers {
        transfer_caps(sender, receiver, info, grant, via)
    } else {
        (0, 0)
    };
    receiver.ctx.set_reg(REG_CPTR, badge);
    receiver
        .ctx
        .set_reg(REG_INFO, MessageInfo::new(info.label(), unwrapped, extra, len).0);
}

fn transfer_caps(sender: &mut Tcb, receiver: &mut Tcb, info: MessageInfo, grant: bool, via: usize) -> (usize, usize) {
    let sbuf = sender.ipc_buffer_ptr().unwrap();
    let rbuf = receiver.ipc_buffer_ptr().unwrap();
    let (rcnode, rindex, window) = unsafe { ((*rbuf).receive_cnode, (*rbuf).receive_index, (*rbuf).receive_depth) };
    let cnode = if grant {
        lookup_cap(receiver.cspace.cap, rcnode)
            .ok()
            .map(|(_, c)| c)
            .filter(|c| c.cap_type() == CapType::CNode)
    } else {
        None
    };
    let receive_slot = |n: usize| {
        let index = rindex.checked_add(n).filter(|_| n < window_slots(window))?;
        lookup_exact(cnode?, index, window_depth(window))
            .ok()
            .filter(|&s| unsafe { (*s).is_empty() })
    };
    let mut received = 0;
    let mut count = 0;
    let mut unwrapped = 0;
    for i in 0..info.extra_caps() {
        let cptr = unsafe { (*sbuf).caps_or_badges[i] };
        let Ok((slot, cap)) = lookup_cap(sender.cspace.cap, cptr) else {
            break;
        };
        if cap.cap_type() == CapType::Endpoint && cap.badge() != 0 && via != 0 && cap.ptr() == via {
            unsafe { (*rbuf).caps_or_badges[i] = cap.badge() };
            unwrapped |= 1 << i;
            count += 1;
            continue;
        }
        let Some(d) = receive_slot(received) else { break };
        let Ok(derived) = crate::syscall::derive(slot, cap) else {
            break;
        };
        cte::insert(derived, slot, d);
        received += 1;
        count += 1;
    }
    (count, unwrapped)
}
