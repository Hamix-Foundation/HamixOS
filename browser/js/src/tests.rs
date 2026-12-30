use std::time::Duration;

use crate::{Value, Vm};

const STACK: usize = 64 << 20;

fn roomy<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    let thread = std::thread::Builder::new().stack_size(STACK).spawn(work);
    thread.expect("a thread").join().expect("the test passes")
}

fn check(cases: &'static [(&str, &str)]) {
    roomy(|| check_all(cases));
}

fn run(source: &str) -> String {
    let mut vm = Vm::new(&mut ());
    vm.limit(Duration::from_secs(5));
    let result = vm.evaluate(&mut (), source);
    vm.run_jobs(&mut (), |_, (), _| {});
    match result {
        Ok(value) => match vm.get_named(&mut (), &Value::Object(vm.global), "out") {
            Ok(out) if !out.is_undefined() => vm.describe(&mut (), &out),
            _ => vm.describe(&mut (), &value),
        },
        Err(error) => format!("! {}", vm.describe(&mut (), &error).lines().next().unwrap_or_default()),
    }
}

fn check_all(cases: &[(&str, &str)]) {
    let failed: Vec<String> = cases
        .iter()
        .map(|(source, wanted)| (source, wanted, run(source)))
        .filter(|(_, wanted, got)| got != *wanted)
        .map(|(source, wanted, got)| format!("{source}\n  wanted {wanted}\n  got    {got}"))
        .collect();
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

#[test]
fn expressions() {
    check(&[
        ("1 + 2 * 3 ** 2", "19"),
        ("0.1 + 0.2", "0.30000000000000004"),
        (
            "1e21 + ' ' + 1e-7 + ' ' + 123456789012345680000",
            "1e+21 1e-7 123456789012345680000",
        ),
        (
            "(5 & 3) + (5 | 3) + (5 ^ 3) + (~5) + (-1 >>> 28) + (1 << 31)",
            "-2147483625",
        ),
        (
            "typeof null + typeof undefined + typeof (() => 1) + typeof Symbol()",
            "objectundefinedfunctionsymbol",
        ),
        ("'b' > 'a' && null == undefined && null !== undefined", "true"),
        ("[] + {} + [1,[2,3]]", "[object Object]1,2,3"),
        ("var a = {b: {c: 5}}; a?.b?.c + (a.x?.y.z ?? 7)", "12"),
        ("var o = {f() { return this.v }, v: 3}; o.f?.() + o['f']()", "6"),
        ("var x = null; x ??= 4; x ||= 5; x &&= 6; x", "6"),
        ("`a${1 + 1}b${'c'}`", "a2bc"),
        ("((a, b = a + 1, ...c) => a + b + c.length)(1, undefined, 3, 4)", "5"),
        ("var i = 5; i++ + ++i + i-- - --i", "14"),
        (
            "var {a, b: [c, , d = 9], ...rest} = {a: 1, b: [2, 3], e: 4, f: 5}; a + c + d + rest.e + rest.f",
            "21",
        ),
        ("void 0 === undefined ? delete {}.x : 1", "true"),
        ("(1, 2, 3)", "3"),
        ("new Date(2020, 1, 29, 12).toISOString()", "2020-02-29T12:00:00.000Z"),
        ("'\\u{1F600}'.length + [...'\\u{1F600}x'].length", "4"),
    ]);
}

#[test]
fn statements() {
    check(&[
        (
            "var s = 0; for (let i = 0; i < 5; i++) { if (i == 3) continue; s += i } s",
            "7",
        ),
        (
            "var f = []; for (let i = 0; i < 3; i++) f.push(() => i); f.map(g => g()).join()",
            "0,1,2",
        ),
        (
            "var r = ''; a: for (const x of [1, 2, 3]) { for (const y of [1, 2]) { if (x == 2) continue a; if (x == 3) break a; r += x + '' + y + ' ' } } r",
            "11 12 ",
        ),
        (
            "var r = []; for (var k in {a: 1, b: 2, 1: 3}) r.push(k); r.join()",
            "1,a,b",
        ),
        (
            "function f(x) { switch (x) { case 1: return 'a'; case 2: case 3: x = 9; default: return x } } f(1) + f(2) + f(5)",
            "a95",
        ),
        (
            "var l = ''; function g() { try { return 'r' } finally { l += 'f' } } g() + l",
            "rf",
        ),
        (
            "var l = ''; try { try { throw 1 } finally { l += 'a' } } catch (e) { l += e } l",
            "a1",
        ),
        (
            "function f() { for (const x of [1, 2]) { try { if (x == 1) continue; return x } finally { f.n = (f.n || 0) + 1 } } } f() + f.n",
            "4",
        ),
        ("do { var q = 1 } while (false); while (q < 10) q *= 2; q", "16"),
        (
            "function h() { return typeof inner; function inner() {} } h()",
            "function",
        ),
        (
            "var r; try { zzz } catch ({name, message}) { r = name + ': ' + message } r",
            "ReferenceError: zzz is not defined",
        ),
        (
            "var r; try { (() => u2)(); let u2 = 1 } catch (e) { r = e.name } r",
            "ReferenceError",
        ),
        ("const c = 1; c = 2", "! TypeError: Assignment to constant variable."),
        (
            "null.foo",
            "! TypeError: Cannot read properties of null (reading 'foo')",
        ),
        ("var obj = {}; obj.nope()", "! TypeError: obj.nope is not a function"),
        ("var a = 1\nvar b = 2\n;[a, b].length", "2"),
        ("if (true) function z() { return 5 } z()", "5"),
        (
            "var r = (function f(n) { return n < 2 ? n : f(n - 1) + f(n - 2) })(15); r",
            "610",
        ),
    ]);
}

#[test]
fn classes_and_generators() {
    check(&[
        (
            "class A { #p = 1; static s = 2; constructor(x) { this.x = x } get p() { return this.#p } set p(v) { this.#p = v } static m() { return this.s } has(o) { return #p in o } } var a = new A(5); a.p = 7; a.p + a.x + A.m() + a.has(a) + a.has({})",
            "15",
        ),
        (
            "class A { constructor() { this.n = 1 } hi() { return 'A' + this.n } } class B extends A { constructor() { super(); this.n = 2 } hi() { return 'B' + super.hi() } } new B().hi()",
            "BA2",
        ),
        (
            "class E extends Error { constructor(m) { super(m); this.name = 'E' } } var e = new E('x'); (e instanceof E) + ' ' + (e instanceof Error) + ' ' + e",
            "true true E: x",
        ),
        (
            "class L extends Array { last() { return this[this.length - 1] } } var l = new L(); l.push(4); l.last() + l.length",
            "5",
        ),
        (
            "class A { x = this.y() ; y() { return 3 } } class B extends A { z = this.x + 1 } new B().z",
            "4",
        ),
        (
            "function* g() { const x = yield 1; try { yield x * 2 } finally { yield 9 } } var i = g(); [i.next().value, i.next(5).value, i.return(3).value, i.next().value, i.next().done].join()",
            "1,10,9,3,true",
        ),
        (
            "function* a() { yield* [1, 2]; yield* b() } function* b() { yield 3 } [...a()].join()",
            "1,2,3",
        ),
        (
            "var it = { *[Symbol.iterator]() { yield 1; yield 2 } }; Math.max(...it) + Array.from(it).length",
            "4",
        ),
        (
            "function P() { if (!(this instanceof P)) return new P(); this.k = 1 } P.prototype.g = function () { return this.k }; P().g()",
            "1",
        ),
        (
            "var o = Object.create({a: 1}, {b: {value: 2}}); o.a + o.b + Object.keys(o).length",
            "3",
        ),
        (
            "var p = new Proxy({}, { get: (t, k) => k + '!', has: () => true, set(t, k, v) { t[k] = v * 2; return true } }); p.x = 2; p.foo + ('z' in p)",
            "foo!true",
        ),
        (
            "var out; (async () => { const a = await 1; const b = await new Promise(r => queueMicrotask(() => r(2))); try { await Promise.reject(3) } catch (e) { out = a + b + e } })(); 0",
            "6",
        ),
        (
            "var out = ''; Promise.resolve(1).then(v => { out += v; throw 2 }).catch(e => { out += e }).finally(() => { out += 'f' }); out += 's'; 0",
            "s12f",
        ),
        (
            "var out; Promise.all([1, Promise.resolve(2)]).then(v => out = v.join('-')); 0",
            "1-2",
        ),
        (
            "var out = ''; (async () => { for await (const x of [Promise.resolve(1), 2]) out += x })(); 0",
            "12",
        ),
        ("function f() { return new.target === f } new f() instanceof f", "true"),
        (
            "function tag(s, ...v) { return s.raw.join('|') + v.join() } tag`a${1}\\n${2}`",
            "a|\\n|1,2",
        ),
        (
            "(function () { return arguments.length + [].slice.call(arguments, 1).join() })(1, 2, 3)",
            "32,3",
        ),
        (
            "var f = function (a, b) { return this.x + a + b }.bind({x: 1}, 2); f(3) + f.length",
            "7",
        ),
    ]);
}

#[test]
fn library() {
    check(&[
        (
            "/(\\d+)-(\\d+)/.test('10-20'); RegExp.$2 + RegExp.$1 + RegExp.$3",
            "2010",
        ),
        (
            "[3, 1, 10, 2].sort().join() + ' ' + [3, 1, 10, 2].sort((a, b) => a - b).join()",
            "1,10,2,3 1,2,3,10",
        ),
        (
            "JSON.stringify({a: [1, null, undefined, 'x\"y'], b: {c: true}, d: undefined, e: new Date(0)})",
            "{\"a\":[1,null,null,\"x\\\"y\"],\"b\":{\"c\":true},\"e\":\"1970-01-01T00:00:00.000Z\"}",
        ),
        ("JSON.stringify([{a: 1}], null, 2)", "[\n  {\n    \"a\": 1\n  }\n]"),
        (
            "var j = JSON.parse('{\"a\":[1,2,{\"b\":\"\\\\u0041\"}],\"c\":-1.5e2}'); j.a[2].b + j.c",
            "A-150",
        ),
        (
            "JSON.parse('{a}')",
            "! SyntaxError: Unexpected token 'a' in JSON at position 1",
        ),
        (
            "'a-b-c'.split('-').join('+') + 'a1b22c'.split(/\\d+/).join() + 'abc'.split('').length",
            "a+b+ca,b,c3",
        ),
        (
            "'John Smith'.replace(/(\\w+)\\s(\\w+)/, '$2, $1') + 'aaa'.replace(/a/g, (m, i) => i)",
            "Smith, John012",
        ),
        (
            "var m = /(?<y>\\d{4})-(?<m>\\d\\d)/.exec('on 2024-05!'); m.index + m.groups.y + m[2]",
            "3202405",
        ),
        ("[...'a1b2'.matchAll(/[a-z](\\d)/g)].map(m => m[1]).join()", "1,2"),
        (
            "/^(?:(?!foo).)*$/.test('bar') + '' + /(?<=\\$)\\d+/.exec('cost $42')[0] + /(a)|b/.exec('b')[1]",
            "true42undefined",
        ),
        (
            "/\\p{L}+/u.exec('123 привіт')[0] + /[^\\s\\S]/.test('x') + /ПРИВІТ/i.test('привіт')",
            "привітfalsetrue",
        ),
        (
            "var m = new Map([[1, 'a'], ['x', 'b']]); m.set(NaN, 'n'); m.delete(1); [...m.keys()].join() + m.get(NaN) + m.size",
            "x,NaNn2",
        ),
        (
            "[...new Set([1, 2, 2, 3])].length + [1, [2, [3]]].flat(Infinity).length",
            "6",
        ),
        (
            "[1, 2, 3, 4].filter(x => x % 2).map(x => x * 2).reduce((a, b) => a + b)",
            "8",
        ),
        (
            "parseInt('42px') + parseFloat('3.5e1x') + Number('0x10') + +'' + Number('1 2')",
            "NaN",
        ),
        (
            "(1234.5678).toFixed(2) + (0.000001234).toString() + (255).toString(16) + (1.005).toFixed(2)",
            "1234.570.000001234ff1.00",
        ),
        (
            "encodeURIComponent('a b&ї') + decodeURIComponent('%D1%97')",
            "a%20b%26%D1%97ї",
        ),
        (
            "Object.entries({a: 1, b: 2}).map(([k, v]) => k + v).join() + Object.assign({}, {q: 1}).q",
            "a1,b21",
        ),
        (
            "(1234567.891).toLocaleString() + ' ' + new Date(0).toLocaleDateString('en-US', {month: 'long', day: 'numeric', year: 'numeric'})",
            "1,234,567.891 January 1, 1970",
        ),
        (
            "new Uint8Array([1, 2, 300])[2] + new Float32Array([0.5])[0] + new Uint16Array(new Uint8Array([1, 1]).buffer)[0]",
            "301.5",
        ),
        (
            "var v = new DataView(new ArrayBuffer(4)); v.setUint16(0, 258); v.getUint8(1) + v.getUint16(0, true)",
            "515",
        ),
        (
            "[1, 2, 3].includes(2) + [1, 2, 3].at(-1) + [..._()].length; function _() { return 'ab' }",
            "6",
        ),
        (
            "Object.prototype.toString.call([]) + Object.prototype.toString.call(null)",
            "[object Array][object Null]",
        ),
        (
            "var o = Object.freeze({a: 1}); o.a = 2; o.b = 3; o.a + Object.keys(o).length + Object.isFrozen(o)",
            "3",
        ),
        (
            "Date.parse('Wed, 09 Aug 1995 00:00:00 GMT') + Date.parse('2024-01-01T00:00:00+02:00')",
            "2511986400000",
        ),
        ("new Function('a', 'b', 'return a + b')(1, 2) + (0, eval)('1 + 1')", "5"),
        (
            "function f() {} f.toString() + Math.max.toString()",
            "function f() {}function max() { [native code] }",
        ),
        (
            "Array.from({length: 3}, (_, i) => i * 2).join() + Array(3).fill(0).length",
            "0,2,43",
        ),
    ]);
}

#[test]
fn limits() {
    roomy(check_limits);
}

fn check_limits() {
    let stopped = |source: &str| {
        let mut vm = Vm::new(&mut ());
        vm.limit(Duration::from_millis(200));
        assert!(vm.evaluate(&mut (), source).is_err(), "{source}");
        vm
    };
    assert!(stopped("for (;;) {}").is_terminated());
    assert!(stopped("try { for (;;) {} } finally { for (;;) {} }").is_terminated());
    stopped("function f() { return f() + 1 } f()");
    stopped("var a = 'x'; for (;;) a += a");
    stopped("/(x+x+)+y/.test('x'.repeat(40))");
    stopped("var o = {}; o.valueOf = () => +o; +o");
    stopped("[".repeat(100_000).as_str());
    stopped("var a = []; for (;;) a.push({})");
}

#[test]
fn memory_is_reclaimed() {
    roomy(check_memory);
}

fn check_memory() {
    let mut vm = Vm::new(&mut ());
    vm.limit(Duration::from_secs(20));
    let source = "var keep = []; for (let i = 0; i < 3000000; i++) { const o = {i, l: [i]}; if (i % 100000 == 0) keep.push(o) } keep.map(o => o.l[0]).length";
    let result = vm.evaluate(&mut (), source).map(|v| vm.describe(&mut (), &v));
    assert_eq!(result.ok().as_deref(), Some("30"));
    assert!(vm.heap.live < 1_000_000, "{}", vm.heap.live);
}

const LINKER: &str = "function link(parts, others) {
    const [run, , sources, , fixed] = parts, out = {};
    let begin;
    const start = new Promise(done => begin = done);
    const define = all => { for (const name in all) Object.defineProperty(out, name, { get: all[name], enumerable: true }); };
    const done = run(define, start, { url: 'here' }, name => Promise.resolve(name + '!'), ...sources.map(i => others[i]));
    return { out, fixed, begin, done };
}";

#[test]
fn modules_share_live_bindings() {
    let mut vm: Vm<()> = Vm::new(&mut ());
    vm.evaluate(&mut (), LINKER).expect("the linker");
    let first = "export let count = 1; export const bump = () => count++; export default class Box { size = 3 }
        export function late() { return typeof this } let hidden = 5; export { hidden as 'a b', hidden as shown };
        await null; count = 10;";
    let second = "import Box, { count, bump, late as tardy } from './first'; import * as all from './first';
        export { shown as again } from './first'; export * from './third';
        bump(); export const seen = [count, new Box().size, tardy(), all['a b'], import.meta.url, typeof this];
        export default await import('x');";
    let third = "export {}";
    for (name, text) in [("first", first), ("second", second), ("third", third)] {
        let parts = vm
            .module(&mut (), text)
            .unwrap_or_else(|e| panic!("{name}: {}", vm.describe(&mut (), &e)));
        vm.set_global(name, parts);
    }
    let script = "const a = link(first, []); let result = '';
        const b = link(second, second[1].map(name => name === './first' ? a.out : {}));
        a.begin(); a.done.then(() => { b.begin(); return b.done }).then(() => {
            result = JSON.stringify([b.out.seen, b.out.again, b.out.default, a.out.count, a.fixed, b.fixed, second[3]]);
        }, e => result = String(e));";
    vm.evaluate(&mut (), script).expect("linked");
    vm.run_jobs(&mut (), |_, (), _| panic!("rejected"));
    let result = vm.evaluate(&mut (), "result").expect("a result");
    let expected = r#"[[11,3,"undefined",5,"here","undefined"],5,"x!",11,["bump"],["seen","default"],[1]]"#;
    assert_eq!(vm.describe(&mut (), &result), expected);
}

#[test]
fn module_syntax_errors_are_reported() {
    let mut vm: Vm<()> = Vm::new(&mut ());
    for text in [
        "import {a from 'x'",
        "export 5",
        "import a from b",
        "export {a",
        "import {a} 'x'",
        "export default",
    ] {
        assert!(vm.module(&mut (), text).is_err(), "{text}");
    }
    assert!(vm.evaluate(&mut (), "import a from 'x'").is_err());
}

#[test]
fn big_integers_are_exact() {
    for (source, expected) in [
        ("2n ** 100n", "1267650600228229401496703205376"),
        (
            "(2n ** 200n + 12345n) / (2n ** 70n + 1n)",
            "1361129467683753853852345508222465998848",
        ),
        ("(2n ** 200n + 12345n) % (2n ** 70n + 1n)", "1152921504606859321"),
        ("-7n / 2n", "-3"),
        ("-7n % 2n", "-1"),
        ("-7n >> 1n", "-4"),
        ("1n << 65n", "36893488147419103232"),
        ("-6n & 0xffn", "250"),
        ("~5n", "-6"),
        ("(-5n) ^ 3n", "-8"),
        ("String(Symbol('a')) + String(Symbol())", "Symbol(a)Symbol()"),
        ("Iterator.from([1, 2]).flatMap(v => [v, v]).toArray().join('')", "1122"),
        (
            "[1].values() instanceof Iterator && Error.isError(new TypeError) && !Error.isError({})",
            "true",
        ),
        (
            "(() => { const r = Proxy.revocable({ a: 1 }, {}); const s = r.proxy.a; r.revoke(); try { r.proxy.a } catch (e) { return s + e.name } })()",
            "1TypeError",
        ),
        (
            "var u = new Uint8Array(4); u.set(new Uint8Array([1, 2]), 1); u.set(u.subarray(1, 3), 2); u.join('')",
            "0112",
        ),
        (
            "RegExp.escape('a.b') + new Set([1, 2]).symmetricDifference(new Set([2, 3])).size",
            "\\x61\\.b2",
        ),
        ("BigInt.asIntN(8, 255n)", "-1"),
        (
            "var d = new DataView(new ArrayBuffer(9)); d.setBigInt64(1, -2n, true); d.getBigInt64(1, true) + ' ' + d.getUint8(1)",
            "-2 254",
        ),
        ("BigInt.asUintN(64, -1n)", "18446744073709551615"),
        ("BigInt.asUintN(65, -1n)", "36893488147419103231"),
        ("BigInt('0x1fffffffffffff')", "9007199254740991"),
        ("BigInt(1e21)", "1000000000000000000000"),
        ("Number(2n ** 64n)", "18446744073709552000"),
        ("(255n).toString(16)", "ff"),
        (
            "(a => b => [a / b, a % b, a * b, a & b, a | b, a ^ b, a >> 13n, a - b].join())(-744539697963226947363228390414865383421561552201689333252735506389571841978960629715127780n)(-8202116501n)",
            "90774094451408103373296427457665220429860552672207079792213196020485522969403702,-7410441078,6106801342313739836175794021653437597055681846500648960347949900346498139420597475815800493661497780,-744539697963226947363228390414865383421561552201689333252735506389571841978960629853543928,-8063700353,744539697963226947363228390414865383421561552201689333252735506389571841978960621789843575,-90886193599026726973050340626814621999702337915245279938078064744820781491572342494523,-744539697963226947363228390414865383421561552201689333252735506389571841978960621513011279",
        ),
        (
            "(a => b => [a / b, a % b, a * b, a & b, a | b, a ^ b, a >> 13n, a - b].join())(-1162920473649503743186468017170276434254978214728205427036045909123547402213106625649595216505466704795101853559196737866914117165911739979584150135942891771402607524987119857662304184158076464987278147145829263n)(6685824831n)",
            "-173938220495610191254570728248604997628448667731511110993994558204653537715922043972197993188114788165484596669235819807991932890338649074245264224443886237288499418806732398170768674773566837558577093,-1738632980,-7775082579204133317023534932384368539276072333393885760146554471274182668521932631418685203611070342162838739700203278444812377892296057909919144032919011403189129088706338899531818927119264458808646335291257064651829553,6677435441,-1162920473649503743186468017170276434254978214728205427036045909123547402213106625649595216505466704795101853559196737866914117165911739979584150135942891771402607524987119857662304184158076464987278147137439873,-1162920473649503743186468017170276434254978214728205427036045909123547402213106625649595216505466704795101853559196737866914117165911739979584150135942891771402607524987119857662304184158076464987278153814875314,-141958065631042937400691896627231010040890895352564139042486072891058032496717117388866603577327478612683331733300383040394789693104460446726580827141466280688794863890029279499792991230233943479892351946513,-1162920473649503743186468017170276434254978214728205427036045909123547402213106625649595216505466704795101853559196737866914117165911739979584150135942891771402607524987119857662304184158076464987278153831654094",
        ),
        (
            "(a => b => [a / b, a % b, a * b, a & b, a | b, a ^ b, a >> 13n, a - b].join())(5690485289129567832n)(-10728629367260437475n)",
            "0,5690485289129567832,-61051107586918982930639271938007304200,5339017532194300952,-10377161610325170595,-15716179142519471547,694639317520699,16419114656390005307",
        ),
        (
            "(a => b => [a / b, a % b, a * b, a & b, a | b, a ^ b, a >> 13n, a - b].join())(13136125050165459753n)(2423943363n)",
            "5419320125,1199379378,31841223130886608220127969339,2151182337,13136125050438220779,13136125048287038442,1603530889912775,13136125047741516390",
        ),
        (
            "(a => b => [a / b, a % b, a * b, a & b, a | b, a ^ b, a >> 13n, a - b].join())(3836981344334872180520381190093840766173718233383829371780590209061311678535442054709626804771258060436844378847953313192165439376017020056614803178212097555425581170530605498705194001639616899848942664409446168n)(-298457917095580114588079120950751318070190924061820549371272042628485892617n)",
            "-12856021316754322150945706875092620365887228477110606009805461256365293293899146368238078527650714004367692302860089689195527814740181533,48034002833476635206165125208939579067497667846803703400814155960285004307,-1145177459964784818023209899311839050844536712702444984278176285724585402937364498479466392190821761294693520681420455674383910672634772889277911676110680819892132935857551455480002951967666393165280778404830761313810309273016061075426584178424221802749178299403057787460108062090141656,3836981344334872180520381190093840766173718233383829371780590209061311678535442054709626804771258060436844378847953313192165439376017019758876882108395596304754545227901725763022937817583642499262723500108428560,-719996025763613337408085008122438334508667877764574970685823464184875009,-3836981344334872180520381190093840766173718233383829371780590209061311678535442054709626804771258060436844378847953313192165439376017019759596878134159209642162630236024164097531605695348217469948546964293303569,468381511759627951723679344493877046652065214036111983859935328254554648258720953944046240816803962455669479839838050926778007736330202643629736716090343939871286763980786804041161377153273547344841633839043,3836981344334872180520381190093840766173718233383829371780590209061311678535442054709626804771258060436844378847953313192165439376017020355072720273792212143504702121281923568896118063460166271120985292895338785",
        ),
        (
            "(a => b => [a / b, a % b, a * b, a & b, a | b, a ^ b, a >> 13n, a - b].join())(4418344695692776775560257088922815741087610448952635778027607136345069732403811851078839326233339384795012349910046805228716899999507508559941031460290933492622657823151067495595547636967721575779690814396197993n)(4057374423n)",
            "1088966468227962400097245619405043442570054976893769357215570719918512616010497252320959712973805421160415381735659648591597803346114184483274402368433063268369367798706377238775122932983432368765560884,405328061,17926878760301590755006598607899869209030660837767971544203918582898759634406680512271567638785704149745838206494150258267858615165850477827558303435222773691761231041933998521776040134910922798153773793179173925242133039,1641286721,4418344695692776775560257088922815741087610448952635778027607136345069732403811851078839326233339384795012349910046805228716899999507508559941031460290933492622657823151067495595547636967721575779690816812285695,4418344695692776775560257088922815741087610448952635778027607136345069732403811851078839326233339384795012349910046805228716899999507508559941031460290933492622657823151067495595547636967721575779690815170998974,539348717735934664985382945425148405894483697381913547122510636760872770068824688852397378690593186620484905994878760403896105956971131416008426691930045592361164285052620543895940873653286325168419288866723,4418344695692776775560257088922815741087610448952635778027607136345069732403811851078839326233339384795012349910046805228716899999507508559941031460290933492622657823151067495595547636967721575779690810338823570",
        ),
        (
            "(a => b => [a / b, a % b, a * b, a & b, a | b, a ^ b, a >> 13n, a - b].join())(12940243841829388815n)(-231812997753178156187858325029616499841n)",
            "0,12940243841829388815,-2999716716631573581293775822889603788243676197988574678415,2306039839411487247,-231812997753178156177224121027198598273,-231812997753178156179530160866610085520,1579619609598314,231812997753178156200798568871445888656",
        ),
        (
            "(a => b => [a / b, a % b, a * b, a & b, a | b, a ^ b, a >> 13n, a - b].join())(4583798029602314624878640593594487950299359337389042180691475978150332751955548200422152880803995685329966019536278350617316987018161136791994015879320347768073197971762739598468948598808552665150002943713677960n)(247733814462721520249909590688925845387114441638859483827509890372541151719n)",
            "18502916283526063475164731883481685074426936466528581262446167335102985896011142641355029996725556665186587338229380448036802251132230877,229095947651869654247572628438156122095860071780316670049623310264320250397,1135561770600088298025288029507080103888435360609839153642375666370735517104975572894850478453159178985442879545969247111055897242815067225850561120763843415164670961280158515147325008811000629265393756408281917099837961927659611626749043030983372665454012068725570722358318191866413240,7441922804122952525868602800611490536679442669776405716412245004827758720,4583798029602314624878640593594487950299359337389042180691475978150332751955548200422152880803995685329966019536278350617316987018161137032285907537918915492114185860077094448903947567891630776247648311427070959,4583798029602314624878640593594487950299359337389042180691475978150332751955548200422152880803995685329966019536278350617316987018161137024843984733795962966245583059465603912224504898115225059835403306599312239,559545657910438796982255931835264642370527262864873313072689938739054291010198754934344834082519004556880617619174603346840452516865373143553957016518597139657372799287443798641229077002997151507568718715048,4583798029602314624878640593594487950299359337389042180691475978150332751955548200422152880803995685329966019536278350617316987018161136544260201416598827518163607282836894211354506959949068837640112571172526241",
        ),
        (
            "(a => b => [a / b, a % b, a * b, a & b, a | b, a ^ b, a >> 13n, a - b].join())(-307460518191208431983576902647348614636224679482248055387502063617682004932757213427427898n)(-756849393n)",
            "406237384920791542451005047773551711940429183223574383427565309043832456284677516,-242080110,232701306564481559683251964737465892046817564477758994995461316635290009500380302798920254152565914,-307460518191208431983576902647348614636224679482248055387502063617682004932757213578984186,-605293105,307460518191208431983576902647348614636224679482248055387502063617682004932757212973691081,-37531801537012748044870227373943922685086020444610358323669685500205322867768214529716,-307460518191208431983576902647348614636224679482248055387502063617682004932757212670578505",
        ),
        (
            "(a => b => [a / b, a % b, a * b, a & b, a | b, a ^ b, a >> 13n, a - b].join())(3556904333759589387380982137166548778614632987228372083877286723806123836336738845553157945300315700711912621951619576805473502157943865700696114618746660283003090578047331753699234676460311108363634219310812206n)(6256237149n)",
            "568537325080160478325400854648220877186993121642673856364278099683353904834009169615184282922443242682121771012747070788104727287399678093739747815104228921070762079266463521601910215002355101479167764,4570747370,22252837028305837960319052262646776068889443649698983977947625158800374618584301639061040191652345048221833492295715277126062070735660078053361947437764827882206788556191600797820470155739994180241933003499916500539840694,5717002252,3556904333759589387380982137166548778614632987228372083877286723806123836336738845553157945300315700711912621951619576805473502157943865700696114618746660283003090578047331753699234676460311108363634219850047103,3556904333759589387380982137166548778614632987228372083877286723806123836336738845553157945300315700711912621951619576805473502157943865700696114618746660283003090578047331753699234676460311108363634214133044851,434192423554637376389280046040838473951981565823775889145176602027114726115324566107563225744667443934559646234328561621761902118889632043542006179046223179077525705328043426965238607966346570845170192786964,3556904333759589387380982137166548778614632987228372083877286723806123836336738845553157945300315700711912621951619576805473502157943865700696114618746660283003090578047331753699234676460311108363634213054575057",
        ),
        (
            "(a => b => [a / b, a % b, a * b, a & b, a | b, a ^ b, a >> 13n, a - b].join())(795674110599604372260014293855484398750160286381696993264532039796082854230999427145441456856966064143733878295843675070513931858169694781339893047421429498322070241423247241149318429054201741710440740304708643n)(-4075703877n)",
            "-195223729351327545492337615639656639056204005564385852771445603185091961044597604642276972973757107953830346025367945314667406063409079898995785911808879312828955615860422639127204291994789036953982007,3786567504,-3242932057399334334686291509542215041699042233577312737287496121187613178402510218801454788588464822088046853026616219470821880456856039144213669348140865059193426677635054778681831057203759481829395936638651177630508911,795674110599604372260014293855484398750160286381696993264532039796082854230999427145441456856966064143733878295843675070513931858169694781339893047421429498322070241423247241149318429054201741710440738679005219,-2450000453,-795674110599604372260014293855484398750160286381696993264532039796082854230999427145441456856966064143733878295843675070513931858169694781339893047421429498322070241423247241149318429054201741710440741129005672,97128187329053268098146276105405810394306675583703246248111821264170270291870047258965021588985115251920639440410604867006095197530480319987779913015311218056893340017486235491860159796655486048637785681727,795674110599604372260014293855484398750160286381696993264532039796082854230999427145441456856966064143733878295843675070513931858169694781339893047421429498322070241423247241149318429054201741710440744380412520",
        ),
        (
            "(a => b => [a / b, a % b, a * b, a & b, a | b, a ^ b, a >> 13n, a - b].join())(-556160759828586399317591345913625026588n)(41801045658227849550983618903168448527n)",
            "-13,-12747166271624355154804300172435195737,-23248101314909433310874107617909670038852581055807949284212931997923084435876,38641482066195701406988817976726935556,-553001196236554251173596544987183513617,-591642678302749952580585362963910449173,-67890717752512988197948162342971806,-597961805486814248868574964816793475115",
        ),
        (
            "let a = []; for (let i = 1; i < 60; i++) a[i * 70000] = i; a.push('end');
             [a.length, a[70000 * 59], a[a.length - 1], a[5], Object.keys(a).length].join()",
            "4130002,59,end,,60",
        ),
        (
            "let b = [1]; b[9000000] = 2; b.length = 1; b[9000000] + ' ' + b.length",
            "undefined 1",
        ),
        (
            "typeof 1n + (1n == 1) + (2n > 1) + (1n === 1n) + (0n ? 1 : 0)",
            "biginttruetruetrue0",
        ),
        ("let i = 1n; i++; ++i; -i", "-3"),
        ("new Map([[1n, 'a']]).get(1n)", "a"),
        ("(() => { try { 1n + 1 } catch (e) { return e.name } })()", "TypeError"),
        (
            "(() => { try { 1n / 0n } catch (e) { return e.name } })()",
            "RangeError",
        ),
    ] {
        let mut vm: Vm<()> = Vm::new(&mut ());
        let value = vm
            .evaluate(&mut (), source)
            .unwrap_or_else(|e| panic!("{source}: {}", vm.describe(&mut (), &e)));
        assert_eq!(vm.describe(&mut (), &value), expected, "{source}");
    }
}

#[test]
fn class_methods_exist_before_static_code() {
    let mut vm: Vm<()> = Vm::new(&mut ());
    let source =
        "let order = []; class A { static x = typeof A.late; static [(order.push('key'), 'y')] = order.push('value');
        static { order.push(typeof this.prototype.f) } static late() {} f() {} [(order.push('method'), 'g')]() {} }
        A.x + order.join()";
    let value = vm.evaluate(&mut (), source).expect("a result");
    assert_eq!(vm.describe(&mut (), &value), "functionkey,method,value,function");
}

#[test]
fn frozen_properties_accept_the_same_description() {
    let mut vm: Vm<()> = Vm::new(&mut ());
    let source = "class A {} Object.defineProperty(A, 'prototype', { writable: false });
        const all = [{ value: 1 }, { enumerable: true }, { get() {} }].map(change => {
            try { Object.defineProperty(A, 'prototype', change); return 'ok' } catch (e) { return e.name }
        }); all.join()";
    let value = vm.evaluate(&mut (), source).expect("a result");
    assert_eq!(vm.describe(&mut (), &value), "TypeError,TypeError,TypeError");
}

#[test]
fn garbage_is_collected_inside_native_calls() {
    let mut vm: Vm<()> = Vm::new(&mut ());
    let source = "function work() {
            let kept = [];
            for (let i = 0; i < 5000000; i++) { const made = { i, next: { i } }; if (i % 1000000 === 0) kept.push(made) }
            return kept.map(k => k.i + k.next.i).join();
        }
        const holder = { get now() { return work.apply(null, []) } };
        Reflect.apply(() => holder.now, null, [])";
    let value = vm
        .evaluate(&mut (), source)
        .unwrap_or_else(|e| panic!("{}", vm.describe(&mut (), &e)));
    assert_eq!(vm.describe(&mut (), &value), "0,2000000,4000000,6000000,8000000");
}

#[test]
fn array_methods_keep_holes() {
    let mut vm: Vm<()> = Vm::new(&mut ());
    let source = "const seen = []; const note = v => (seen.push(v), v);
        const joined = new Array(3).concat('a', 'b').map(note);
        const cut = [, 1, , 2].slice(0, 3); const list = [1, , 3]; const gone = list.splice(1, 1);
        const turned = [, 1].reverse();
        [seen.join(), joined.length, 0 in joined, 0 in cut, 1 in cut, 0 in gone, gone.length, list.join(),
            1 in turned, [...[, 1]].map(note).length, seen.length].join(' ')";
    let value = vm.evaluate(&mut (), source).expect("a result");
    assert_eq!(
        vm.describe(&mut (), &value),
        "a,b 5 false false true false 1 1,3 false 2 4"
    );
}

#[test]
fn objects_that_grow_apart_keep_their_own_properties() {
    let mut vm: Vm<()> = Vm::new(&mut ());
    let source = "const make = (n, tail) => { const o = {}; for (let i = 0; i < n; i++) o['k' + i] = i; o[tail] = tail; return o };
        const all = [make(12, 'x'), make(12, 'y'), make(3, 'x'), make(20, 'z'), make(12, 'x'), make(60, 'w')];
        delete all[4].k5; all[4].k5 = 'again';
        const far = {}; far[4000] = 1; far[2] = 2; const wide = []; wide[70000] = 1; wide[5] = 2;
        [all.map(o => Object.keys(o).length).join(), 'x' in all[1], 'k13' in all[0], all[3].k19, all[4].k5,
            all[5].k59, all[2].k3, Object.keys(far).join(), wide.length, wide[70000]].join(' ')";
    let value = vm.evaluate(&mut (), source).expect("a result");
    assert_eq!(
        vm.describe(&mut (), &value),
        "13,13,4,21,13,61 false false 19 again 59  2,4000 70001 1"
    );
}

#[test]
fn calls_through_call_and_apply_return_and_throw() {
    let mut vm: Vm<()> = Vm::new(&mut ());
    let source = "function add(a, b) { if (b > 9) throw new Error('big ' + this.n); return this.n + a + (b ?? 0) }
        const at = { n: 1 }; let out = [add.call(at, 2, 3), add.apply(at, [2]), add.call.call(add, at, 4, 5)];
        try { add.apply(at, [1, 10]) } catch (e) { out.push(e.message) }
        class A { constructor(x) { this.x = x } } let i = 0, sum = 0;
        while (i < 5) { sum += i; i++ } for (let j = 3; j; j -= 1) sum -= j;
        out.push(new A(7).x, Function.prototype.call.apply(add, [at, 1, 1]), sum); out.join()";
    let value = vm.evaluate(&mut (), source).expect("a result");
    assert_eq!(vm.describe(&mut (), &value), "6,3,10,big 1,7,3,4");
}

#[test]
fn borrowed_methods_keep_their_super() {
    let mut vm: Vm<()> = Vm::new(&mut ());
    let source = "class A { m() { return 'A' } } class B extends A { m() { return super.m() + 'B' } own() { return { f: () => super.m() }.f() } }
        const b = new B, box = { borrowed: b.m, ['also']: b.m };
        const o = { __proto__: { x() { return 'p' } }, x() { return super.x() + 'o' }, ['y']() { return super.x() + 'y' } };
        const \u{2118} = 'id'; [box.borrowed.call(b), b.m(), b.own(), o.x(), o.y(), \u{2118}].join()";
    let value = vm.evaluate(&mut (), source).expect("a result");
    assert_eq!(vm.describe(&mut (), &value), "AB,AB,A,po,py,id");
}

#[test]
fn delegation_passes_values_errors_and_results() {
    check(&[
        (
            "function* a() { const x = yield 1; return x + 1 } function* b() { return (yield* a()) * 2 }
             const i = b(); [i.next().value, i.next(7).value, i.next().done].join()",
            "1,16,true",
        ),
        (
            "const l = []; function* a() { try { yield 1 } catch (e) { l.push(e); yield 2 } finally { l.push('f') } return 5 }
             function* b() { l.push(yield* a()); yield* [8] } const i = b(); i.next(); l.push(i.throw('e').value, i.next().value); l.join()",
            "e,f,5,2,8",
        ),
        (
            "const l = []; function* a() { try { yield 1 } finally { l.push('f') } }
             function* b() { try { yield* a() } finally { l.push('g') } } const i = b(); i.next(); l.push(i.return(4).value); l.join()",
            "f,g,4",
        ),
    ]);
}

#[test]
fn a_write_after_an_inherited_read_makes_an_own_property() {
    let source = "function f(o) { const a = o.x; o.x = 1; return a + ':' + o.x + ':' + Object.keys(o) }
        class A { constructor() { this.y = 2 } } A.prototype.x = 5;
        const out = [f(new A), f(new A)]; out.push(new A().y); out.join()";
    assert_eq!(roomy(move || run(source)), "5:1:y,x,5:1:y,x,2");
}

#[test]
fn async_generators() {
    let source = "var out = 'pending'; const wait = (v) => new Promise((r) => r(v));
        async function* inner() { yield wait(1); try { yield 2 } finally { log.push('closed') } }
        async function* outer() { const got = yield 0; log.push(got); yield* inner(); const x = await wait(3); yield x; return 9 }
        const log = [];
        (async () => {
            const g = outer();
            await g.next(); log.push((await g.next('sent')).value);
            for await (const v of g) log.push(v);
            const early = inner(); await early.next(); await early.next();
            log.push((await early.return(7)).value);
            async function* failing() { yield 1; throw new Error('bad') }
            try { for await (const v of failing()) log.push('f' + v) } catch (e) { log.push(e.message) }
            const both = inner(); const pair = await Promise.all([both.next(), both.next()]);
            log.push(pair.map((p) => p.value).join('+'), Object.prototype.toString.call(both));
            out = log.join();
        })()";
    let wanted = "sent,1,2,closed,3,closed,7,f1,bad,1+2,[object AsyncGenerator]";
    assert_eq!(roomy(move || run(source)), wanted);
}

#[test]
fn properties_added_by_the_same_code() {
    check(&[
        (
            "function P(a) { this.a = a; this.b = 2 } const l = []; for (let i = 0; i < 4; i++) l.push(new P(i)); l.map(p => p.a + p.b).join()",
            "2,3,4,5",
        ),
        (
            "function f(o) { o.v = 1; return o.v } const l = [f({}), f({})]; Object.defineProperty(Object.prototype, 'v', { set(x) { this.w = x }, get() { return 'got' }, configurable: true }); l.push(f({}), f(Object.freeze({}))); delete Object.prototype.v; l.push(f({}), f(Object.freeze({}))); l.join()",
            "1,1,got,got,1,",
        ),
        (
            "function r(o) { return o.missing } class A {} const l = [r(new A), r(new A)]; A.prototype.missing = 4; l.push(r(new A)); Object.prototype.other = 1; l.push(r({})); l.join()",
            ",,4,",
        ),
        (
            "typeof 'a' + typeof null + typeof (() => 1) + typeof 1n",
            "stringobjectfunctionbigint",
        ),
    ]);
}

#[test]
fn a_proxy_is_asked_even_where_a_plain_object_was_read_before() {
    check(&[
        (
            "const read = (o) => o && o.flag; const plain = [], asked = new Proxy([], { get: () => 'trap' });\
             [read(asked), read(plain), read(asked), read(plain), read(asked)].join()",
            "trap,,trap,,trap",
        ),
        (
            "const call = (o) => o.forEach; const plain = [], asked = new Proxy([], { get: () => 'trap' });\
             [call(plain) === Array.prototype.forEach, call(asked), call(plain) === Array.prototype.forEach].join()",
            "true,trap,true",
        ),
    ]);
}

#[test]
fn names_inside_with_come_from_the_object_first() {
    check(&[
        ("var o = {a: 1}, b = 2; with (o) { var out = a + b }", "3"),
        ("var o = {a: 1}; var a = 5; with (o) { a = 7 } o.a * 10 + a", "75"),
        (
            "var o = {a: 1}; var z = 0; with (o) { z = a; a += 2; a++ } [z, o.a].join()",
            "1,4",
        ),
        (
            "var o = {f() { return this.g }, g: 'own'}; with (o) { var out = f() }",
            "own",
        ),
        (
            "function f(o) { with (o || {}) { return typeof q + typeof missing } } f({q: 1})",
            "numberundefined",
        ),
        (
            "var out; with ({n: 'x'}) { out = [1, 2].map((v) => n + v).join() } out",
            "x1,x2",
        ),
        ("var o = {v: 1}; with (o) { let v = 2; v = 3 } o.v", "1"),
        (
            "try { eval('with({})'.repeat(40) + 'x') } catch (e) { var out = e.name }",
            "SyntaxError",
        ),
        (
            "var p = {a: 'outer'}, q = {b: 'inner'}; with (p) { with (q) { var out = a + b } }",
            "outerinner",
        ),
        (
            "var t = new Function('obj', 'var p = \\'\\'; with (obj || {}) { p += name; } return p;'); t({name: 'hx'})",
            "hx",
        ),
    ]);
}

#[test]
fn ukrainian_is_formatted_as_ukrainians_write_it() {
    check(&[
        (
            "new Date(2026, 11, 28, 14, 5, 9).toLocaleDateString('uk-UA')",
            "28.12.2026",
        ),
        (
            "new Date(2026, 11, 28).toLocaleDateString('uk', {day: 'numeric', month: 'long', year: 'numeric'})",
            "28 грудня 2026 р.",
        ),
        (
            "new Date(2026, 11, 28).toLocaleDateString(['uk-UA'], {month: 'long'})",
            "грудень",
        ),
        (
            "new Date(2026, 11, 28, 14, 5).toLocaleTimeString('uk', {hour: '2-digit', minute: '2-digit'})",
            "14:05",
        ),
        (
            "new Intl.DateTimeFormat('uk', {weekday: 'long'}).format(new Date(2026, 11, 28))",
            "понеділок",
        ),
        ("(1234567.5).toLocaleString('uk-UA')", "1\u{a0}234\u{a0}567,5"),
        (
            "new Intl.NumberFormat('uk-UA', {style: 'currency', currency: 'UAH'}).format(99)",
            "99,00\u{a0}₴",
        ),
        (
            "[1, 3, 5, 11, 21, 22, 1.5].map((n) => new Intl.PluralRules('uk').select(n)).join()",
            "one,few,many,many,one,few,other",
        ),
        ("new Intl.RelativeTimeFormat('uk').format(-2, 'days')", "2 дні тому"),
        (
            "new Intl.RelativeTimeFormat('uk', {numeric: 'auto'}).format(1, 'day')",
            "завтра",
        ),
        ("new Intl.ListFormat('uk').format(['а', 'б', 'в'])", "а, б і в"),
        (
            "['яр', 'ґава', 'іній', 'гай', 'їжак', 'жук', 'єнот', 'ехо'].sort((a, b) => a.localeCompare(b, 'uk')).join()",
            "гай,ґава,ехо,єнот,жук,іній,їжак,яр",
        ),
        ("new Date(2026, 11, 28).toLocaleDateString('en-US')", "12/28/2026"),
    ]);
}

#[test]
fn direct_eval_sees_the_scope_of_the_call() {
    check(&[
        ("(function () { var a = 1; return eval('a + 1'); })()", "2"),
        ("(function () { var a = 1; eval('a = 5'); return a; })()", "5"),
        (
            "(function (p) { let b = 2; { const c = 3; return eval('p + b + c'); } })(1)",
            "6",
        ),
        (
            "(function () { var U = 7; return function () { return eval('U'); }; })()()",
            "7",
        ),
        (
            "(function () { var x = 'near'; return eval('(function () { return x; })')(); })()",
            "near",
        ),
        ("(function () { var x = 1; return eval('eval(\"x + 1\")'); })()", "2"),
        ("var o = { n: 4, f() { return eval('this.n'); } }; o.f()", "4"),
        ("(function () { return eval('arguments.length'); })(1, 2, 3)", "3"),
        (
            "var g = 'global'; (function () { var g = 'local'; return (0, eval)('g'); })()",
            "global",
        ),
        (
            "(function () { const k = 1; try { eval('k = 2'); } catch (e) { return e.name + k; } })()",
            "TypeError1",
        ),
        ("(function () { var y = 1; eval('var y = 9'); return y; })()", "9"),
        ("(function () { let v = 1; eval('let v = 2'); return v; })()", "1"),
        (
            "(function () { var eval = (t) => 'own ' + t; return eval('code'); })()",
            "own code",
        ),
        (
            "(function () { eval('var eval = 1; function f() {}; var made = 2'); return 0; })(); typeof eval + typeof f + typeof made",
            "functionundefinedundefined",
        ),
        (
            "(function () { return eval('var k = 1; (function () { return k + 1; })()'); })()",
            "2",
        ),
        ("(function () { return eval('let z = 3; eval(\"z\")'); })()", "3"),
        ("eval('var top = 1'); top", "1"),
        (
            "(function () { var n = 0; for (let i = 0; i < 3; i++) n += eval('i'); return n; })()",
            "3",
        ),
    ]);
}

#[test]
fn what_is_still_reachable_survives_many_collections() {
    check(&[
        (
            "const kept = []; for (let i = 0; i < 200000; i++) { const o = { i, f: () => o.i }; if (i % 1000 === 0) kept.push(o) } kept.map((o) => o.f()).reduce((a, b) => a + b)",
            "19900000",
        ),
        (
            "let last; for (let i = 0; i < 100000; i++) last = [i]; for (let i = 0; i < 100000; i++) ({}); last[0]",
            "99999",
        ),
    ]);
}

#[test]
fn a_property_read_while_absent_can_still_be_added_at_the_same_place() {
    check(&[
        (
            "(function () { const make = () => ({ a: 1 }); let s = ''; for (let i = 0; i < 3; i++) { const o = make(); if (!o.x) o.x = i + 5; s += Object.keys(o) + '=' + o.x + o.a + ';'; } return s; })()",
            "a,x=51;a,x=61;a,x=71;",
        ),
        (
            "(function () { const o = { a: 1 }, p = { a: 2 }; for (const q of [o, p]) { q.y; q.y = q.a * 10; } return JSON.stringify([o, p]); })()",
            "[{\"a\":1,\"y\":10},{\"a\":2,\"y\":20}]",
        ),
    ]);
}

#[test]
fn a_proxy_lists_only_what_it_describes_as_enumerable() {
    check(&[(
        "const all = { x: 1, y: 2, z: 3 }; const p = new Proxy({}, { ownKeys: () => ['x', 'y', 'z'], \
         getOwnPropertyDescriptor: (_, k) => k === 'y' ? undefined : { value: all[k], configurable: true, enumerable: k !== 'z' }, \
         get: (_, k) => all[k] }); const names = []; for (const k in p) names.push(k); \
         [Object.keys(p), names, JSON.stringify(p), Object.keys({ ...p }), Reflect.ownKeys(p).length, Object.keys(Object.assign({}, p))].join(';')",
        "x;x;{\"x\":1};x;3;x",
    )]);
}

#[test]
fn typed_arrays_share_an_abstract_class() {
    check(&[(
        "const T = Object.getPrototypeOf(Uint8Array); [T.name, new Float32Array(1) instanceof T, [] instanceof T, \
         Object.getPrototypeOf(Int8Array) === T, T.prototype.constructor === T].join()",
        "TypedArray,true,false,true,true",
    )]);
}

#[test]
fn a_proxy_names_its_prototype() {
    check(&[(
        "class A {} const bare = new Proxy({}, { getPrototypeOf: () => null }); const like = new Proxy({}, { getPrototypeOf: () => A.prototype }); \
         const plain = new Proxy(new A(), {}); [Object.getPrototypeOf(bare), like instanceof A, Reflect.getPrototypeOf(plain) === A.prototype, plain instanceof A].join()",
        ",true,true,true",
    )]);
}

#[test]
fn a_search_skips_only_positions_that_cannot_match() {
    assert_eq!(
        run(r#"const all = (r, t) => (t.match(r) || []).join('|');
               [all(/\d+|x/g, 'a1b22x'), all(/[A-C]z/gi, 'qazCZbz'), all(/(?=b)./g, 'abab'), all(/a*/g, 'ba'),
                all(/\bno/g, 'no nono'), all(/(?<!a)b/g, 'abcb'), all(/é|e/g, 'xéye'), all(/k/gi, 'aKk'),
                all(/^b/gm, 'a\nb'), all(/(?:x|)y/g, 'zyxy'), all(/$/g, 'ab').length].join()"#),
        "1|22|x,az|CZ|bz,b|b,|a|,no|no,b,é|e,K|k,b,y|xy,0"
    );
}

#[test]
fn reflect_set_writes_to_the_receiver() {
    assert_eq!(
        run(
            r#"const sealed = Object.defineProperty({}, 'a', { configurable: true });
               const first = Reflect.set(Object.getPrototypeOf(sealed), 'a', 1, sealed);
               const proto = { set b(v) { this.got = v } }, own = {};
               const second = Reflect.set(proto, 'b', 2, own);
               const base = { c: 1 }, other = {};
               Reflect.set(base, 'c', 3, other);
               const seen = [];
               const proxy = new Proxy({}, { set(t, k, v, r) { seen.push(k); return Reflect.set(t, k, v, r) } });
               proxy.d = 4;
               [first, ({}).a, second, own.got, 'got' in proto, base.c, other.c, proxy.d, seen.join(),
                Reflect.set(Object.freeze({ e: 1 }), 'e', 2)].join()"#
        ),
        "false,,true,2,false,1,3,4,d,false"
    );
}

#[test]
fn builtins_pass_the_checks_that_polyfills_make() {
    assert_eq!(
        run(r#"let closed = 0;
               const walk = { next: () => ({ done: false }), return: () => (closed++, {}), [Symbol.iterator]() { return this } };
               try { for (const x of walk) throw 1 } catch {}
               try { Array.from(walk, () => { throw 1 }) } catch {}
               const raw = '9007199254740993';
               const sliced = [1];
               (sliced.constructor = {})[Symbol.species] = function () { return { made: true } };
               let pushed = false;
               try { Object.defineProperty([], 'length', { writable: false }).push() } catch (e) { pushed = e instanceof TypeError }
               [closed, JSON.parse(raw, (k, v, c) => c.source) === raw, JSON.stringify({ a: JSON.rawJSON(raw) }),
                JSON.stringify('\uDEAD'), sliced.slice().made, pushed, [, 1].includes(undefined), Symbol().description,
                (25).toPrecision(1), Math.hypot(Infinity, NaN)].join()"#),
        r#"2,true,{"a":9007199254740993},"\udead",true,true,true,,3e+1,Infinity"#
    );
}

#[test]
fn assigning_through_super_calls_the_parent_setter() {
    assert_eq!(
        run(r#"class N { set d(v) { this.got = v } }
               class C extends N { set d(v) { super.d = v + 1; super.plain = v } }
               const c = new C(); c.d = 1;
               [c.got, c.plain, Object.keys(c).join()].join()"#),
        "2,1,got,plain"
    );
}

#[test]
fn a_function_in_a_block_may_share_a_name_with_an_outer_binding() {
    assert_eq!(
        run(r#"const out = [];
               (function () { let l = 1; { function l() {} out.push(typeof l) } out.push(l) })();
               (function () { { function l() { return 2 } out.push(l()) } let l = 3; out.push(l) })();
               (function () { const [l] = [4]; if (l) { function l() {} } out.push(l) })();
               (function () { { function f() { return 5 } } out.push(f()) })();
               (function () { label: function h() { return 6 } out.push(h()) })();
               (function (x) { { function x() {} } out.push(x) })(7);
               out.join()"#),
        "function,1,2,3,4,5,6,7"
    );
}
