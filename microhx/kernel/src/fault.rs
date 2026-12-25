use microhx_abi::Rights;
use microhx_abi::object::fault as label;

use crate::cap::CapType;
use crate::cap::lookup::lookup_cap;
use crate::object::endpoint::{self, SendArgs};
use crate::object::obj;
use crate::object::sched_context::SchedContext;
use crate::object::tcb::{self, Tcb};

const _: () = assert!(label::VM_PC == 0 && label::VM_ADDR == 1 && label::VM_ACCESS == 2);

#[derive(Clone, Copy, Debug)]
pub enum Fault {
    Vm {
        addr: usize,
        pc: usize,
        write: bool,
        exec: bool,
    },
    UnknownSyscall {
        number: usize,
        pc: usize,
    },
    Exception {
        code: usize,
        pc: usize,
        info: usize,
    },
    Timeout {
        badge: usize,
        consumed_us: usize,
    },
}

impl Fault {
    fn label(&self) -> usize {
        match self {
            Fault::Vm { .. } => label::VM_FAULT,
            Fault::UnknownSyscall { .. } => label::UNKNOWN_SYSCALL,
            Fault::Exception { .. } => label::USER_EXCEPTION,
            Fault::Timeout { .. } => label::TIMEOUT,
        }
    }

    fn encode(&self, t: &mut Tcb) {
        let (l, words): (usize, &[usize]) = match *self {
            Fault::Vm { addr, pc, write, exec } => {
                (label::VM_FAULT, &[pc, addr, write as usize | (exec as usize) << 1])
            }
            Fault::UnknownSyscall { number, pc } => (label::UNKNOWN_SYSCALL, &[pc, number]),
            Fault::Exception { code, pc, info } => (label::USER_EXCEPTION, &[pc, code, info]),
            Fault::Timeout { badge, consumed_us } => (label::TIMEOUT, &[badge, consumed_us]),
        };
        t.fault_label = l;
        t.fault_len = words.len();
        t.fault_msg[..words.len()].copy_from_slice(words);
    }
}

fn deliver(t: &mut Tcb, f: Fault, cptr: usize) -> bool {
    crate::trace::record_as(crate::trace::Kind::Fault, t.tid, f.label());
    if cptr != 0
        && let Ok((_, cap)) = lookup_cap(t.cspace.cap, cptr)
        && cap.cap_type() == CapType::Endpoint
        && cap.rights().contains(Rights::WRITE)
        && crate::cluster::local_pa(cap.ptr())
    {
        f.encode(t);
        t.in_fault = true;
        let args = SendArgs {
            badge: cap.badge(),
            grant: false,
            grant_reply: false,
            call: true,
            blocking: true,
        };
        endpoint::send(obj(cap.ptr()), t, args);
        return true;
    }
    false
}

pub fn raise_timeout(t: &mut Tcb, sc: &SchedContext) -> bool {
    if t.in_fault || t.timeout_ep == 0 {
        return false;
    }
    let f = Fault::Timeout {
        badge: sc.badge,
        consumed_us: crate::time::to_us(sc.consumed) as usize,
    };
    deliver(t, f, t.timeout_ep)
}

pub fn is_timeout(t: &Tcb) -> bool {
    t.in_fault && t.fault_label == label::TIMEOUT
}

pub fn raise(t: &mut Tcb, f: Fault) {
    if deliver(t, f, t.fault_ep) {
        return;
    }
    crate::kwarn!("microhx: thread '{}' faulted with no handler: {:x?}", t.name(), f);
    tcb::suspend(t);
}

pub fn pending_vm_address(t: &Tcb) -> Option<usize> {
    (t.in_fault && t.fault_label == label::VM_FAULT).then(|| t.fault_msg[label::VM_ADDR])
}

pub fn handle_reply(replier: &Tcb, _caller: &mut Tcb) -> bool {
    crate::ipc::info(replier).label() == 0
}
