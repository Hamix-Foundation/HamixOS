use std::process::ExitCode;
use std::time::Instant;

use hxweb_js::Vm;

const CASES: [(&str, &str); 15] = [
    ("loop", "let s = 0; for (let i = 0; i < 1000000; i++) s += i; s"),
    (
        "call",
        "function f(a) { return a } let s = 0; for (let i = 0; i < 1000000; i++) s += f(i); s",
    ),
    (
        "method",
        "class A { m(a) { return this.x + a } } const o = new A; o.x = 1; let s = 0; for (let i = 0; i < 1000000; i++) s += o.m(i); s",
    ),
    (
        "closure",
        "const g = k => () => k; let s = 0; for (let i = 0; i < 1000000; i++) s += g(i)(); s",
    ),
    (
        "object",
        "let o; for (let i = 0; i < 1000000; i++) o = { a: i, b: 2, c: 3 }; o.a",
    ),
    (
        "array",
        "const a = []; for (let i = 0; i < 1000000; i++) a.push(i); let s = 0; for (const x of a) s += x; s",
    ),
    (
        "forEach",
        "const a = Array.from({ length: 1000 }, (_, i) => i); let s = 0; for (let i = 0; i < 1000; i++) a.forEach(x => { s += x }); s",
    ),
    (
        "string",
        "let s = ''; for (let i = 0; i < 300000; i++) s += 'ab'; s.length",
    ),
    (
        "chars",
        "const t = 'abcdefghij'.repeat(1000); let s = 0; for (let i = 0; i < 1000000; i++) s += t.charCodeAt(i % 10000); s",
    ),
    (
        "dictionary",
        "const o = {}; for (let i = 0; i < 200000; i++) o['k' + i] = i; let s = 0; for (const k in o) s += o[k]; s",
    ),
    (
        "map",
        "const m = new Map; for (let i = 0; i < 300000; i++) m.set('k' + i % 1000, i); m.size",
    ),
    (
        "shapes",
        "const a = [{ x: 1 }, { y: 0, x: 2 }, { z: 0, x: 3 }, { w: 0, x: 4 }]; let s = 0; for (let i = 0; i < 1000000; i++) s += a[i & 3].x; s",
    ),
    (
        "apply",
        "function f(a, b) { return a + b } let s = 0; for (let i = 0; i < 500000; i++) s += f.apply(null, [i, 1]); s",
    ),
    (
        "arguments",
        "function f() { return arguments.length } let s = 0; for (let i = 0; i < 500000; i++) s += f(i, 1); s",
    ),
    (
        "throw",
        "let s = 0; for (let i = 0; i < 50000; i++) { try { throw new Error('x') } catch (e) { s++ } } ; s",
    ),
];

fn main() -> ExitCode {
    let wanted: Vec<String> = std::env::args().skip(1).collect();
    let chosen: Vec<(&str, &str)> = match wanted.is_empty() {
        true => CASES.to_vec(),
        false => wanted
            .iter()
            .flat_map(|w| CASES.into_iter().filter(move |(name, _)| name == w))
            .collect(),
    };
    for (name, source) in chosen {
        let mut vm: Vm<()> = Vm::new(&mut ());
        let started = Instant::now();
        let source = format!(
            "(function () {{ {} }})()",
            source
                .rsplit_once("; ")
                .map_or(source.into(), |(a, b)| format!("{a}; return {b}"))
        );
        match vm.evaluate(&mut (), &source) {
            Ok(_) => println!("{name:<12}{:>9.1} ms", started.elapsed().as_secs_f64() * 1000.0),
            Err(error) => {
                println!("{name}: {}", vm.describe(&mut (), &error));
                return ExitCode::FAILURE;
            }
        }
    }
    ExitCode::SUCCESS
}
