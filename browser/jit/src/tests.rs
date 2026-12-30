use hxweb_js::{Value, Vm};

const SCRIPTS: [&str; 16] = [
    "(function () { let s = 0; for (let i = 0; i < 100000; i++) s += i; return s })()",
    "(function () { let s = 0; for (let i = 0; i < 50000; i++) { s += i * 3 - 1; s /= 1.5 } return s })()",
    "(function () { let s = 0; for (let i = -5000; i < 50000; i++) s += i % 7; return s })()",
    "(function () { let s = 1; for (let i = 0; i < 50000; i++) s = (s << 5 ^ s >>> 3 | i & 255) >> 1; return s })()",
    "(function () { let n = 0, i = 0; while (i < 30000) { if (i == 7 || i > 29000 && i !== 29500) n++; i++ } return n })()",
    "(function () { let n = 0, i = 0; do { n -= -i; i++ } while (i < 30000); return n })()",
    "(function () { let s = 0; for (let i = 0; i < 4000; i++) { s += i } s += 'x'; return s })()",
    "(function () { let s = 0; for (let i = 0; i < 40000; i++) { if (i > 30000) s = s + 'a'; else s += 1 } return s.length })()",
    "(function () { let s = 0, o = 'abc'; for (let i = 0; i < 40000; i++) { let t = o; if (t) s++ } return s + o })()",
    "(function () { let s = 0; for (let i = 0; i < 2000; i++) for (let j = 0; j < 50; j++) { if (j == 20) continue; if (j > 40) break; s += j } return s })()",
    "(function () { let s = 0; for (let i = 0; i < 30000; i++) { s += !i; s += i < 100 ? 2 : -0; s = -s } return [s, 1 / (s * 0)] + '' })()",
    "(function () { let x = 0; for (let i = 0; i < 30000; i++) { x = NaN; x = x < 1 || x >= 1 || x == x ? 1 : 2 } return x })()",
    "(function () { let s = 0; for (let i = 0; i < 20000; i++) s += (i * 1e18 | 0) + (-i % 3) + (5.5 % 2); return Object.is(s, -0) + ' ' + s })()",
    "(function () { let s = 0; for (const c of 'abcdefgh'.repeat(400)) { let k = 0; while (k < 30) k++; s += k; s += c } return s.length })()",
    "(function () { function f(n) { let s = 0; for (let i = 0; i < n; i++) s += i; return s } return f(5000) + f(10) + f('3000') + f(undefined) })()",
    "(function () { let u, s = 0; for (let i = 0; i < 9000; i++) { if (u) s += 100; u = null; s += u == null ? 1 : 0 } return s })()",
];

fn outcomes() -> Vec<String> {
    let mut vm: Vm<()> = Vm::new(&mut ());
    SCRIPTS
        .iter()
        .map(|source| match vm.evaluate(&mut (), source) {
            Ok(Value::Number(n)) => format!("{n}"),
            Ok(Value::String(s)) => s.to_string(),
            Ok(_) => "other".into(),
            Err(error) => vm.describe(&mut (), &error),
        })
        .collect()
}

#[test]
fn compiled_loops_agree_with_the_interpreter() {
    let interpreted = outcomes();
    crate::start_here().expect("code memory");
    let compiled = outcomes();
    for ((source, a), b) in SCRIPTS.iter().zip(interpreted).zip(compiled) {
        assert_eq!(a, b, "{source}");
    }
}
