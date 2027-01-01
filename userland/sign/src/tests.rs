extern crate std;

use super::*;

fn hex<const N: usize>(text: &str) -> [u8; N] {
    from_hex(text.as_bytes()).unwrap()
}

#[test]
fn sha256_vectors() {
    assert_eq!(
        sha256(b"abc"),
        hex("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
    );
    assert_eq!(
        sha256(b""),
        hex("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855")
    );
    let long = b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq";
    assert_eq!(
        sha256(long),
        hex("248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1")
    );
    let mut streamed = Sha256::new();
    for chunk in long.chunks(7) {
        streamed.update(chunk);
    }
    assert_eq!(streamed.finish(), sha256(long));
    let million = std::vec![b'a'; 1_000_000];
    assert_eq!(
        sha256(&million),
        hex("cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0")
    );
}

#[test]
fn sha512_vectors() {
    assert_eq!(
        sha512(b"abc"),
        hex(
            "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"
        )
    );
    assert_eq!(
        sha512(b""),
        hex(
            "cf83e1357eefb8bdf1542850d66d8007d620e4050b5715dc83f4a921d36ce9ce47d0d13c5d85f2b0ff8318d2877eec2f63b931bd47417a81a538327af927da3e"
        )
    );
}

const RFC8032: [(&str, &str, &str, &str); 3] = [
    (
        "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60",
        "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a",
        "",
        "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b",
    ),
    (
        "4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb",
        "3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c",
        "72",
        "92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00",
    ),
    (
        "c5aa8df43f9f837bedb7442f31dcb7b166d38535076f094b85ce3a2e0b4458f7",
        "fc51cd8e6218a1a38da47ed00230f0580816ed13ba3303ac5deb911548908025",
        "af82",
        "6291d657deec24024827e69c3abe01a30ce548a284743a445e3680d7db5ac3ac18ff9b538d16f290ae67f760984dc6594a7c15e9716ed28dc027beceea1ec40a",
    ),
];

fn message(text: &str) -> std::vec::Vec<u8> {
    text.as_bytes()
        .chunks(2)
        .map(|pair| u8::from_str_radix(core::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}

#[test]
fn ed25519_rfc8032() {
    for (secret, public, msg, signature) in RFC8032 {
        let secret: [u8; 32] = hex(secret);
        let public: [u8; 32] = hex(public);
        let signature: [u8; 64] = hex(signature);
        let msg = message(msg);
        assert_eq!(public_key(&secret), public);
        assert_eq!(sign(&secret, &msg), signature);
        assert!(verify(&public, &msg, &signature));
    }
}

#[test]
fn ed25519_rejects_tampering() {
    let (secret, _, _, _) = RFC8032[1];
    let secret: [u8; 32] = hex(secret);
    let public = public_key(&secret);
    let signature = sign(&secret, b"pantry index");
    assert!(verify(&public, b"pantry index", &signature));
    assert!(!verify(&public, b"pantry indey", &signature));
    for byte in [0, 31, 32, 63] {
        let mut bad = signature;
        bad[byte] ^= 1;
        assert!(!verify(&public, b"pantry index", &bad));
    }
    let mut other = public;
    other[0] ^= 1;
    assert!(!verify(&other, b"pantry index", &signature));
    let mut high_s = signature;
    high_s[63] |= 0xf0;
    assert!(!verify(&public, b"pantry index", &high_s));
}

#[test]
fn hex_round_trip() {
    let bytes = [0x00, 0x7f, 0xab, 0xff];
    let mut out = [0u8; 8];
    assert_eq!(to_hex(&bytes, &mut out), Some(8));
    assert_eq!(&out, b"007fabff");
    assert_eq!(from_hex::<4>(&out), Some(bytes));
    assert_eq!(from_hex::<4>(b"007fabfg"), None);
    assert_eq!(to_hex(&bytes, &mut [0u8; 7]), None);
}

#[test]
fn x25519_matches_rfc_7748() {
    let mut nine = [0u8; 32];
    nine[0] = 9;
    let once: [u8; 32] = crate::from_hex(b"422c8e7a6227d7bca1350b3e2bb7279f7897b87bb6854b783c60e80311ae3079").unwrap();
    assert_eq!(crate::x25519(&nine, &nine), once);
    let (alice, bob) = ([7u8; 32], [0x5au8; 32]);
    assert_eq!(
        crate::x25519(&alice, &crate::x25519_base(&bob)),
        crate::x25519(&bob, &crate::x25519_base(&alice))
    );
}

#[test]
fn sha384_matches_fips_180() {
    let expected: [u8; 48] = crate::from_hex(
        b"cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7",
    )
    .unwrap();
    assert_eq!(crate::sha384(b"abc"), expected);
}

mod slh {
    use crate::{SlhKey, sha256, slh_verify};

    const MESSAGE: &[u8] = b"hybrid signature test";
    const SEED: [u8; 48] = [
        0x42, 0xbd, 0x8d, 0x58, 0xc2, 0xa6, 0x79, 0x36, 0x04, 0x65, 0xd8, 0x10, 0xf5, 0x12, 0x2a, 0x1b, 0xac, 0x75,
        0x26, 0x2b, 0x17, 0xe8, 0xa9, 0x9d, 0xf0, 0xb2, 0xad, 0x51, 0x4f, 0xba, 0xf1, 0x8f, 0x39, 0xa1, 0x57, 0x9d,
        0xfd, 0x2a, 0x68, 0x86, 0xd3, 0xe2, 0xe9, 0x85, 0xc7, 0x91, 0x23, 0xc2,
    ];
    const PUBLIC: [u8; 32] = [
        0x39, 0xa1, 0x57, 0x9d, 0xfd, 0x2a, 0x68, 0x86, 0xd3, 0xe2, 0xe9, 0x85, 0xc7, 0x91, 0x23, 0xc2, 0x22, 0x7e,
        0xf9, 0x5b, 0x5d, 0x0f, 0x29, 0xff, 0x82, 0x94, 0x1d, 0xa2, 0x48, 0x79, 0xdb, 0x11,
    ];
    const SIGNATURE_DIGEST: [u8; 32] = [
        0x96, 0x14, 0x7a, 0x7b, 0x9d, 0x59, 0xa5, 0x15, 0xdd, 0x82, 0xc9, 0xa2, 0xc6, 0x43, 0xa0, 0x31, 0xad, 0xd6,
        0x11, 0xc2, 0xd8, 0xf9, 0xe1, 0xab, 0x8d, 0x2c, 0x8f, 0xf7, 0xab, 0x10, 0xcf, 0xa0,
    ];
    const STRIDE: usize = 211;

    #[test]
    fn signs_exactly_like_openssl() {
        let key = SlhKey::new(&SEED);
        assert_eq!(*key.public(), PUBLIC);
        let signature = key.sign(MESSAGE);
        assert_eq!(sha256(&signature), SIGNATURE_DIGEST);
        assert!(slh_verify(&PUBLIC, MESSAGE, &signature));
        assert!(!slh_verify(&PUBLIC, b"another message", &signature));
        assert!(!slh_verify(&SEED[..32].try_into().unwrap(), MESSAGE, &signature));
        for at in (0..signature.len()).step_by(STRIDE) {
            let mut forged = signature;
            forged[at] ^= 1;
            assert!(!slh_verify(&PUBLIC, MESSAGE, &forged), "byte {at}");
        }
    }
}
