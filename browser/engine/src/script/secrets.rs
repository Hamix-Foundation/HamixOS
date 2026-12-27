use hxweb_js::{Call, Outcome, Value};
use hxweb_tls::{AesCtr, AesGcm, Hash};

use super::Machine;
use super::natives::Method;
use crate::page::Page;

const NONCE: usize = 12;
const TAG: usize = 16;
const COUNTER: usize = 16;
const MAX_ROUNDS: f64 = 2_000_000.0;
const MAX_STRETCHED: f64 = 1024.0;

pub const SECRETS: &[Method] = &[
    ("digest", 2, |vm, page, call| {
        let hash = hash(vm, page, &call)?;
        let data = bytes(vm, &call, 1);
        Ok(vm.typed_bytes(hash.of(&data).as_slice().to_vec()).into())
    }),
    ("hmac", 3, |vm, page, call| {
        let hash = hash(vm, page, &call)?;
        let (key, data) = (bytes(vm, &call, 1), bytes(vm, &call, 2));
        Ok(vm.typed_bytes(hash.hmac(&key, &[&data]).as_slice().to_vec()).into())
    }),
    ("stretch", 5, |vm, page, call| {
        let hash = hash(vm, page, &call)?;
        let (key, salt) = (bytes(vm, &call, 1), bytes(vm, &call, 2));
        let rounds = vm.integer_arg(page, &call, 3)?;
        let length = vm.integer_arg(page, &call, 4)?;
        if !(1.0..=MAX_ROUNDS).contains(&rounds) || !(0.0..=MAX_STRETCHED).contains(&length) {
            return vm.range_error("The key cannot be derived this way");
        }
        let out = stretch(hash, &key, &salt, rounds as u32, length as usize);
        Ok(vm.typed_bytes(out).into())
    }),
    ("seal", 4, |vm, _, call| {
        let (key, nonce) = (bytes(vm, &call, 0), bytes(vm, &call, 1));
        let (extra, mut data) = (bytes(vm, &call, 2), bytes(vm, &call, 3));
        let (Some(cipher), Ok(nonce)) = (gcm(&key), <[u8; NONCE]>::try_from(nonce)) else {
            return Ok(Value::Null);
        };
        cipher.apply(&nonce, &mut data);
        let tag = cipher.tag(&nonce, &extra, &data);
        data.extend_from_slice(&tag);
        Ok(vm.typed_bytes(data).into())
    }),
    ("unseal", 4, |vm, _, call| {
        let (key, nonce) = (bytes(vm, &call, 0), bytes(vm, &call, 1));
        let (extra, mut data) = (bytes(vm, &call, 2), bytes(vm, &call, 3));
        let (Some(cipher), Ok(nonce)) = (gcm(&key), <[u8; NONCE]>::try_from(nonce)) else {
            return Ok(Value::Null);
        };
        let Some(length) = data.len().checked_sub(TAG) else {
            return Ok(Value::Null);
        };
        let theirs = data.split_off(length);
        let ours = cipher.tag(&nonce, &extra, &data);
        if ours.iter().zip(&theirs).fold(0, |all, (a, b)| all | (a ^ b)) != 0 {
            return Ok(Value::Null);
        }
        cipher.apply(&nonce, &mut data);
        Ok(vm.typed_bytes(data).into())
    }),
    ("counted", 3, |vm, _, call| {
        let (key, counter) = (bytes(vm, &call, 0), bytes(vm, &call, 1));
        let mut data = bytes(vm, &call, 2);
        let Ok(counter) = <[u8; COUNTER]>::try_from(counter) else {
            return Ok(Value::Null);
        };
        if !is_key(&key) {
            return Ok(Value::Null);
        }
        AesCtr::new(&key, counter).apply(&mut data);
        Ok(vm.typed_bytes(data).into())
    }),
];

const fn is_key(key: &[u8]) -> bool {
    matches!(key.len(), 16 | 24 | 32)
}

fn gcm(key: &[u8]) -> Option<AesGcm> {
    is_key(key).then(|| AesGcm::new(key))
}

fn bytes(vm: &Machine, call: &Call, index: usize) -> Vec<u8> {
    vm.bytes_of(&vm.arg(call, index)).unwrap_or_default()
}

fn hash(vm: &mut Machine, page: &mut Page, call: &Call) -> Outcome<Hash> {
    match vm.integer_arg(page, call, 0)? as u32 {
        256 => Ok(Hash::Sha256),
        384 => Ok(Hash::Sha384),
        512 => Ok(Hash::Sha512),
        _ => vm.type_error("The digest is not supported"),
    }
}

fn stretch(hash: Hash, key: &[u8], salt: &[u8], rounds: u32, length: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(length + hash.size());
    let mut block = 1u32;
    while out.len() < length {
        let mut last = hash.hmac(key, &[salt, &block.to_be_bytes()]);
        let mut sum = last.as_slice().to_vec();
        for _ in 1..rounds {
            last = hash.hmac(key, &[last.as_slice()]);
            sum.iter_mut().zip(last.as_slice()).for_each(|(s, l)| *s ^= l);
        }
        out.extend(sum);
        block += 1;
    }
    out.truncate(length);
    out
}
