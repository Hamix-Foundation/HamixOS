use alloc::vec::Vec;

use crate::TlsError;
use crate::aes::{AesGcm, substitute_word};
use crate::chacha::ChaChaPoly;
use crate::digest::Hash;
use crate::own::TrustStore;
use crate::trust::decode_pem;

fn hex(text: &str) -> Vec<u8> {
    let digits: Vec<u8> = text.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    digits
        .chunks(2)
        .map(|pair| u8::from_str_radix(core::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}

#[test]
fn substitution_matches_fips_197() {
    assert_eq!(substitute_word([0x00, 0x01, 0x53, 0xff]), [0x63, 0x7c, 0xed, 0x16]);
}

#[test]
fn aes_gcm_matches_the_specification() {
    let key = hex("feffe9928665731c6d6a8f9467308308");
    let nonce: [u8; 12] = hex("cafebabefacedbaddecaf888").try_into().unwrap();
    let extra = hex("feedfacedeadbeeffeedfacedeadbeefabaddad2");
    let mut data = hex("d9313225f88406e5a55909c5aff5269a86a7a9531534f7da2e4c303d8a318a72
         1c3c0c95956809532fcf0e2449a6b525b16aedf5aa0de657ba637b39");
    let gcm = AesGcm::new(&key);
    gcm.apply(&nonce, &mut data);
    assert_eq!(
        data,
        hex("42831ec2217774244b7221b784d0d49ce3aa212f2c02a4e035c17e2329aca12e
             21d514b25466931c7d8f6a5aac84aa051ba30b396a0aac973d58e091")
    );
    assert_eq!(
        gcm.tag(&nonce, &extra, &data).to_vec(),
        hex("5bc94fbc3221a5db94fae95ae7121a47")
    );
}

#[test]
fn chacha_poly_matches_rfc_8439() {
    let key: [u8; 32] = core::array::from_fn(|i| 0x80 + i as u8);
    let nonce: [u8; 12] = hex("070000004041424344454647").try_into().unwrap();
    let extra = hex("50515253c0c1c2c3c4c5c6c7");
    let mut data = b"Ladies and Gentlemen of the class of '99: If I could offer you only one tip for the future, sunscreen would be it.".to_vec();
    let cipher = ChaChaPoly::new(&key);
    cipher.apply(&nonce, &mut data);
    assert_eq!(data[..16].to_vec(), hex("d31a8d34648e60db7b86afbc53ef7ec2"));
    assert_eq!(
        cipher.tag(&nonce, &extra, &data).to_vec(),
        hex("1ae10b594f09e26a7e902ecbd0600691")
    );
}

#[test]
fn hmac_matches_rfc_4231() {
    let tag = Hash::Sha256.hmac(b"Jefe", &[b"what do ya want ", b"for nothing?"]);
    assert_eq!(
        tag.as_slice(),
        hex("5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843")
    );
}

const ROOT: &str = include_str!("testdata/root.pem");
const LEAF: &str = include_str!("testdata/leaf.pem");
const FORGED: &str = include_str!("testdata/forged.pem");
const IN_2027: u64 = 1_800_000_000;
const IN_2001: u64 = 1_000_000_000;
const IN_2128: u64 = 5_000_000_000;

fn judge(store: &TrustStore, chain: &[Vec<u8>], host: &str, now: u64) -> Result<(), TlsError> {
    store.verify(chain, host, now).map(drop)
}

#[test]
fn certificates_are_judged() {
    let store = TrustStore::from_pem(ROOT);
    let leaf = decode_pem(LEAF);
    assert_eq!(judge(&store, &leaf, "good.example", IN_2027), Ok(()));
    assert_eq!(judge(&store, &leaf, "a.wild.example", IN_2027), Ok(()));
    for host in [
        "bad.example",
        "a.b.wild.example",
        "wild.example",
        "good.example.evil.example",
    ] {
        assert_eq!(judge(&store, &leaf, host, IN_2027), Err(TlsError::WrongHost));
    }
    for now in [IN_2001, IN_2128] {
        assert_eq!(judge(&store, &leaf, "good.example", now), Err(TlsError::Expired));
    }
    assert_eq!(
        judge(&TrustStore::default(), &leaf, "good.example", IN_2027),
        Err(TlsError::UnknownIssuer)
    );
    assert_eq!(
        judge(&store, &[], "good.example", IN_2027),
        Err(TlsError::BadCertificate)
    );
}

#[test]
fn a_leaf_cannot_issue_and_a_changed_one_fails() {
    let store = TrustStore::from_pem(ROOT);
    let mut chain = decode_pem(FORGED);
    chain.extend(decode_pem(LEAF));
    assert_eq!(
        judge(&store, &chain, "good.example", IN_2027),
        Err(TlsError::UnknownIssuer)
    );
    let mut changed = decode_pem(LEAF);
    if let Some(byte) = changed[0].last_mut() {
        *byte ^= 1;
    }
    assert_eq!(
        judge(&store, &changed, "good.example", IN_2027),
        Err(TlsError::BadSignature)
    );
}
