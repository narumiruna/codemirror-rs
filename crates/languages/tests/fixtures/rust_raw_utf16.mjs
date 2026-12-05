// node rust_raw_utf16.mjs <local npm archives>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const cases = [
    ['empty', ''],
    ['keywords and specialized primitives', 'type T = i32; struct S { x: f64 } fn f() -> bool { let Val = false; Val && true }'],
    ['control flow and contextual and-and', 'fn f() { let v = &&x; if left && right { 1 } else { 0 } }'],
    ['generic delimiters and comparison', 'fn f<T: Trait<U>>() { let v: Vec<Vec<i32>>; let x = 1 < 2 && 2 >= 1; }'],
    ['closure pipe and logical or', 'fn f() { let closure = |a, b| a || b; let empty = || 1; }'],
    ['numeric scanners distinguish field, range, and float', 'fn f() { let v = (1..2, 1.foo, 2., 3.4e+5f64, 6_7E-8f32, 9f32, 0xff); }'],
    ['raw string accepts isolated units and CRLF', 'const RAW: &str = r###"a😀\ud800\r\n"##\udc00"###;'],
    ['raw byte string and trailing hashes', 'const RAW: &[u8] = br##"😀\udc00#\ud800"##;'],
    ['comment terminator sees LF after content CR', '// 😀\ud800\rstill comment\r\nfn x() {}'],
    ['nested block comments hold original units', '/* 😀\udc00\r\n/* \ud800 */ outer */\rfn x() {}'],
    ['normal string with original code units', 'let s = "\ud800😀\udc00";'],
    ['character literals using pairs and lone units', "fn f() { let ch = ('😀', '\ud800', '\udc00'); }"],
    ['byte literals with lone units', "fn f() { let ch = (b'\ud800', b'\udc00'); }"],
    ['escape followed by a lone surrogate', 'const V: &str = "\\\ud800";'],
    ['keywords with non-ASCII lookalikes', 'fn f() { let ifſ = trüë; let truℯ = ifſ; }'],
    ['raw identifier is not specialized', 'fn r#type() { let r#let = if true { 1 } else { 2 }; }'],
    ['invalid isolated identifier after pair and CRLF', '// 😀\r\nfn \ud800() {} fn y() {}'],
    ['invalid low unit outside a literal', '/* 😀 */\r\nfn f() {}\udc00fn y() {}'],
    ['unexpected close inside missing operand', '/*\ud800😀*/\r\nfn f() { let v = (1 + ); let t = 2; }'],
    ['unterminated raw string keeps exact error offset', '/*😀*/ const A: &str = r##"\udc00😀"#;'],
    ['unterminated comment and EOF after a lone high', 'fn f() { /*😀\ud800'],
    ['open type parameters and following item', '/*😀\udc00*/\r\nstruct S<T { x: T } fn f() {}'],
];

function snapshot(parser, source) {
    try {
        const nodes = [];
        let depth = 0;
        parser.parse(source).iterate({
            enter(node) { nodes.push([depth++, node.type.id, node.name, node.from, node.to, node.type.isError]); },
            leave() { depth--; },
        });
        return {nodes};
    } catch (error) {
        const match = /^No parse at (\d+)$/.exec(error.message);
        if (!(error instanceof SyntaxError) || !match) throw error;
        return {offset: Number(match[1])};
    }
}

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'rust-raw-utf16-'));
try {
    const {pins, load} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    assert.equal(pins.get('@lezer/rust').version, '1.0.3');
    assert.equal(pins.get('@codemirror/lang-rust').version, '6.0.2');
    const {parser} = await load('@lezer/rust');
    const {rustLanguage} = await load('@codemirror/lang-rust');
    const {NodeProp} = await load('@lezer/common');
    const {foldNodeProp, indentNodeProp, languageDataProp} = await load('@codemirror/language');
    console.log(JSON.stringify({properties: rustLanguage.parser.nodeSet.types.map(row => [
        row.id, row.name, row.isTop, row.isError, row.isSkipped, row.isAnonymous,
        row.prop(NodeProp.group) ?? null, row.prop(NodeProp.openedBy) ?? null,
        row.prop(NodeProp.closedBy) ?? null, row.prop(NodeProp.isolate) ?? null,
        row.prop(languageDataProp) === rustLanguage.data,
        typeof row.prop(foldNodeProp) === 'function', typeof row.prop(indentNodeProp) === 'function',
    ])}));
    for (const [name, source] of cases) {
        const units = source.split('').map(ch => ch.charCodeAt(0));
        const outcomes = {};
        for (const strict of [true, false]) {
            const bare = snapshot(parser.configure({strict}), source);
            assert.deepEqual(snapshot(rustLanguage.parser.configure({strict}), source), bare, name);
            outcomes[strict ? 'strict' : 'recovering'] = bare;
        }
        assert.equal(outcomes.recovering.nodes[0][4], units.length, name);
        console.log(JSON.stringify({name, units, ...outcomes}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
