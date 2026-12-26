use alloc::vec::Vec;

use crate::aes::{Aes, KEY_BYTES};
use crate::eapol::{ACKNOWLEDGE, Draft, ENCRYPTED, INSTALL, KeyFrame, NONCE_BYTES, Nonce, PAIRWISE, SECURE, SIGNED};
use crate::frame::{ELEMENT_RSN, ELEMENT_VENDOR, elements, find_element};
use crate::sha1::expand;
use crate::{Address, PairwiseMaster, rsn, wrap};

const LABEL: &[u8] = b"Pairwise key expansion";
const GROUP_KEY_HEADER: [u8; 4] = [0x00, 0x0f, 0xac, 0x01];
const GROUP_INDEX_MASK: u8 = 3;

#[derive(Clone)]
pub struct Pairwise {
    pub confirmation: [u8; KEY_BYTES],
    pub encryption: [u8; KEY_BYTES],
    pub temporal: [u8; KEY_BYTES],
}

impl Pairwise {
    pub fn derive(master: &PairwiseMaster, a: (&Address, &Nonce), b: (&Address, &Nonce)) -> Self {
        let mut context = Vec::with_capacity(2 * (size_of::<Address>() + NONCE_BYTES));
        context.extend_from_slice(a.0.min(b.0));
        context.extend_from_slice(a.0.max(b.0));
        context.extend_from_slice(a.1.min(b.1));
        context.extend_from_slice(a.1.max(b.1));
        let mut keys = [0; 3 * KEY_BYTES];
        expand(master, LABEL, &context, &mut keys);
        let key = |n: usize| core::array::from_fn(|i| keys[n * KEY_BYTES + i]);
        Self {
            confirmation: key(0),
            encryption: key(1),
            temporal: key(2),
        }
    }
}

pub struct Group {
    pub key: [u8; KEY_BYTES],
    pub index: u8,
    pub received: u64,
}

#[derive(Default)]
pub struct Reaction {
    pub reply: Option<Vec<u8>>,
    pub pairwise: Option<[u8; KEY_BYTES]>,
    pub group: Option<Group>,
}

struct Proposal {
    their_nonce: Nonce,
    own_nonce: Nonce,
    keys: Pairwise,
}

pub struct Supplicant {
    master: PairwiseMaster,
    own: Address,
    peer: Address,
    advertised: Vec<u8>,
    proposal: Option<Proposal>,
    installed: Option<(Nonce, Pairwise)>,
    replay: Option<u64>,
}

fn group_key(data: &[u8], counter: u64) -> Option<Group> {
    elements(data).find_map(|(id, body)| {
        let body = body.strip_prefix(&GROUP_KEY_HEADER).filter(|_| id == ELEMENT_VENDOR)?;
        Some(Group {
            index: body.first()? & GROUP_INDEX_MASK,
            key: body.get(2..)?.try_into().ok()?,
            received: counter,
        })
    })
}

impl Supplicant {
    pub fn new(master: PairwiseMaster, own: Address, peer: Address, advertised: &[u8]) -> Self {
        Self {
            master,
            own,
            peer,
            advertised: advertised.to_vec(),
            proposal: None,
            installed: None,
            replay: None,
        }
    }

    pub fn receive(&mut self, bytes: &[u8], random: impl FnOnce(&mut Nonce)) -> Option<Reaction> {
        let frame = KeyFrame::parse(bytes)?;
        if !frame.has(ACKNOWLEDGE) || self.replay.is_some_and(|last| frame.replay <= last) {
            return None;
        }
        match (frame.has(PAIRWISE), frame.has(SIGNED)) {
            (true, false) => Some(self.answer_proposal(&frame, random)),
            (true, true) => self.confirm(&frame),
            (false, true) => self.renew_group(&frame),
            (false, false) => None,
        }
    }

    fn answer_proposal(&mut self, frame: &KeyFrame, random: impl FnOnce(&mut Nonce)) -> Reaction {
        let known = self.proposal.take().filter(|known| known.their_nonce == frame.nonce);
        let proposal = known.unwrap_or_else(|| {
            let mut own_nonce = [0; NONCE_BYTES];
            random(&mut own_nonce);
            Proposal {
                their_nonce: frame.nonce,
                own_nonce,
                keys: Pairwise::derive(&self.master, (&self.own, &own_nonce), (&self.peer, &frame.nonce)),
            }
        });
        let reply = Draft {
            flags: PAIRWISE | SIGNED,
            key_bytes: 0,
            replay: frame.replay,
            nonce: proposal.own_nonce,
            counter: 0,
            data: &rsn::OWN,
        };
        let reply = reply.build(Some(&proposal.keys.confirmation));
        self.proposal = Some(proposal);
        Reaction {
            reply: Some(reply),
            ..Reaction::default()
        }
    }

    fn acknowledge(&mut self, frame: &KeyFrame, flags: u16, keys: &Pairwise) -> Vec<u8> {
        self.replay = Some(frame.replay);
        let reply = Draft {
            flags,
            key_bytes: 0,
            replay: frame.replay,
            nonce: [0; NONCE_BYTES],
            counter: 0,
            data: &[],
        };
        reply.build(Some(&keys.confirmation))
    }

    fn confirm(&mut self, frame: &KeyFrame) -> Option<Reaction> {
        if !frame.has(INSTALL | SECURE | ENCRYPTED) {
            return None;
        }
        let fits = |nonce: &Nonce, keys: &Pairwise| *nonce == frame.nonce && frame.is_signed_with(&keys.confirmation);
        let proposed = self.proposal.as_ref().filter(|p| fits(&p.their_nonce, &p.keys));
        let is_new = proposed.is_some();
        let repeated = || self.installed.as_ref().filter(|(nonce, keys)| fits(nonce, keys));
        let keys = match proposed {
            Some(proposal) => proposal.keys.clone(),
            None => repeated()?.1.clone(),
        };
        let data = wrap::unwrap(&Aes::new(&keys.encryption), frame.data)?;
        if find_element(&data, ELEMENT_RSN) != Some(&self.advertised) {
            return None;
        }
        let group = group_key(&data, frame.counter)?;
        let reply = self.acknowledge(frame, PAIRWISE | SIGNED | SECURE, &keys);
        if is_new {
            self.proposal = None;
            self.installed = Some((frame.nonce, keys.clone()));
        }
        Some(Reaction {
            reply: Some(reply),
            pairwise: is_new.then_some(keys.temporal),
            group: Some(group),
        })
    }

    fn renew_group(&mut self, frame: &KeyFrame) -> Option<Reaction> {
        let keys = self.installed.as_ref()?.1.clone();
        if !frame.has(SECURE | ENCRYPTED) || !frame.is_signed_with(&keys.confirmation) {
            return None;
        }
        let data = wrap::unwrap(&Aes::new(&keys.encryption), frame.data)?;
        let group = group_key(&data, frame.counter)?;
        Some(Reaction {
            reply: Some(self.acknowledge(frame, SIGNED | SECURE, &keys)),
            pairwise: None,
            group: Some(group),
        })
    }
}
