use hxwlan::aes::Aes;
use hxwlan::{ccm, pairwise_master, wrap};

fn hex(text: &str) -> Vec<u8> {
    let digits: Vec<u8> = text.bytes().filter(u8::is_ascii_hexdigit).collect();
    let value = |digit: u8| (digit as char).to_digit(16).unwrap() as u8;
    digits
        .chunks(2)
        .map(|pair| value(pair[0]) << 4 | value(pair[1]))
        .collect()
}

fn aes(key: &str) -> Aes {
    Aes::new(&hex(key).try_into().unwrap())
}

#[test]
fn aes_matches_fips_197() {
    let aes = aes("000102030405060708090a0b0c0d0e0f");
    let plain = hex("00112233445566778899aabbccddeeff").try_into().unwrap();
    let sealed = aes.encrypt(&plain);
    assert_eq!(sealed.to_vec(), hex("69c4e0d86a7b0430d8cdb78070b4c55a"));
    assert_eq!(aes.decrypt(&sealed), plain);
}

#[test]
fn aes_matches_fips_197_appendix_b() {
    let aes = aes("2b7e151628aed2a6abf7158809cf4f3c");
    let mut pair = [hex("3243f6a8885a308d313198a2e0370734").try_into().unwrap(); 2];
    aes.encrypt_pair(&mut pair);
    assert_eq!(pair[0].to_vec(), hex("3925841d02dc09fbdc118597196a0b32"));
    assert_eq!(pair[0], pair[1]);
}

#[test]
fn aes_undoes_itself_for_every_byte_value() {
    let aes = aes("ffeeddccbbaa99887766554433221100");
    for value in 0..=u8::MAX {
        let block = core::array::from_fn(|i| value.wrapping_mul(i as u8 | 1).wrapping_add(i as u8));
        assert_eq!(aes.decrypt(&aes.encrypt(&block)), block);
    }
}

#[test]
fn key_wrap_matches_rfc_3394() {
    let aes = aes("000102030405060708090a0b0c0d0e0f");
    let plain = hex("00112233445566778899aabbccddeeff");
    let wrapped = wrap::wrap(&aes, &plain).unwrap();
    assert_eq!(wrapped, hex("1fa68b0a8112b447aef34bd8fb5a7b829d3e862371d2cfe5"));
    assert_eq!(wrap::unwrap(&aes, &wrapped), Some(plain));
    for bit in 0..wrapped.len() * 8 {
        let mut damaged = wrapped.clone();
        damaged[bit / 8] ^= 1 << (bit % 8);
        assert_eq!(wrap::unwrap(&aes, &damaged), None);
    }
}

#[test]
fn passphrases_match_ieee_802_11() {
    let master = |phrase: &[u8], name: &[u8]| pairwise_master(phrase, name).unwrap().to_vec();
    assert_eq!(
        master(b"password", b"IEEE"),
        hex("f42c6fc52df0ebef9ebb4b90b38a5f902e83fe1b135a70e23aed762e9710a12e")
    );
    assert_eq!(
        master(b"ThisIsAPassword", b"ThisIsASSID"),
        hex("0dc0d6eb90555ed6419756b9a15ec3e3209b63df707dd508d14581f8982721af")
    );
    assert_eq!(pairwise_master(b"short", b"IEEE"), None);
    assert_eq!(pairwise_master(&[b'a'; 64], b"IEEE"), None);
}

#[test]
fn ccm_matches_ieee_802_11() {
    let aes = aes("c97c1f67ce371185514a8a19f2bdd52f");
    let nonce = hex("005030f1844408b5039776e70c").try_into().unwrap();
    let associated = hex("08400fd2e128a57c5030f1844408abaea5b8fcba0000");
    let plain = hex("f8ba1a55d02f85ae967bb62fb6cda8eb7e78a050");
    let mut sealed = vec![1, 2, 3];
    sealed.extend_from_slice(&plain);
    ccm::seal(&aes, &nonce, &associated, &mut sealed, 3).unwrap();
    assert_eq!(
        sealed[3..],
        hex("f3d0a2fe9a3dbf2342a643e43246e80c3c04d0197845ce0b16f97623")
    );
    assert_eq!(ccm::open(&aes, &nonce, &associated, &sealed[3..]), Some(plain));
    for at in 3..sealed.len() {
        let mut damaged = sealed.clone();
        damaged[at] ^= 1;
        assert_eq!(ccm::open(&aes, &nonce, &associated, &damaged[3..]), None);
    }
}
