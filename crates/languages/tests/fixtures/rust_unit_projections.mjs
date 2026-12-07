// node crates/languages/tests/fixtures/rust_unit_projections.mjs <local npm archives>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const units = source => source.split('').map(unit => unit.charCodeAt(0));
const span = value => value ? [value.from, value.to] : null;
function nodes(tree) {
    const rows = [];
    let depth = 0;
    tree.iterate({enter(node) {
        rows.push([depth++, node.type.id, node.name, node.from, node.to]);
    }, leave() { depth--; }});
    return rows;
}

assert.equal(process.argv.length, 3, 'provide a directory of pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'rust-unit-projections-'));
try {
    const {load, pins, installed} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const rustModule = await load('@codemirror/lang-rust');
    const {rust, rustLanguage} = rustModule;
    const {parser} = await load('@lezer/rust');
    const {EditorState} = await load('@codemirror/state');
    const {foldable, getIndentation, IndentContext, indentUnit, syntaxTree} = await load('@codemirror/language');
    const exports = Object.keys(rustModule);
    assert.deepEqual(exports, ['rust', 'rustLanguage']);
    assert.equal(rust().language, rustLanguage);
    assert.equal(rust().support.length, 0);
    assert.equal(rustLanguage.name, 'rust');
    assert.equal(rustLanguage.allowsNesting, false);
    console.log(JSON.stringify({kind: 'pins', exports, packages: [...installed.keys()].sort()
        .map(name => [name, pins.get(name).version, pins.get(name).integrity])}));

    const open = (doc, separator) => EditorState.create({doc, extensions: [rust(), indentUnit.of('\t'),
        ...(separator === null ? [] : [EditorState.lineSeparator.of(separator)])]});
    const parse = (languageParser, doc, strict) => {
        try {
            return nodes(languageParser.configure({strict}).parse(doc));
        } catch (error) {
            const match = /^No parse at (\d+)$/.exec(error.message);
            if (!(error instanceof SyntaxError) || !match) throw error;
            return {offset: Number(match[1])};
        }
    };
    const raw = doc => [true, false].map(strict => {
        const bare = parse(parser, doc, strict);
        assert.deepEqual(parse(rustLanguage.parser, doc, strict), bare);
        return bare;
    });
    const logical = state => {
        const text = state.doc.toString();
        const lines = Array.from({length: state.doc.lines}, (_, index) => {
            const {from, to} = state.doc.line(index + 1);
            return [from, to, span(foldable(state, from, to)), getIndentation(state, from)];
        });
        const probes = [...new Set([text.indexOf('😀') + 1, text.indexOf('else'),
            text.indexOf('next'), text.length].filter(pos => pos >= 0))];
        const indentation = probes.map(pos => [pos,
            ...[false, true].map(simulateDoubleBreak => getIndentation(new IndentContext(state, {
                simulateBreak: pos, simulateDoubleBreak,
            }), pos))]);
        return {units: units(text), nodes: nodes(syntaxTree(state)), lines, indentation};
    };
    for (const [name, source, separator] of [
        ['default CRLF with an unfinished comment', '/*\ud800😀\r\n😀x', null],
        ['explicit LF keeps CR as content', '/*\ud800😀\r\n😀x', '\n'],
        ['custom separator and Rust continuation', '/*\udc00😀*/|\tfn f() {|\t\tif check|\t\t{|\t\t\tfoo(one,|\t\t\t  next);|\t\t} else {|\t\t\tnext();|\t\t}|\t}|', '|'],
    ]) {
        const base = open(source, separator);
        const pos = base.doc.toString().indexOf('😀') + 1;
        const rawPos = source.indexOf('😀') + 1;
        const insert = '\udc00';
        const right = base.update({changes: {from: pos, to: pos + 1, insert}}).state;
        const rawRight = source.slice(0, rawPos) + insert + source.slice(rawPos + 1);
        const before = logical(base), after = logical(right);
        assert.deepEqual(after, logical(open(rawRight, separator)), name);
        if (name.includes('comment') || name.includes('keeps CR')) {
            // The fold end is allowed between the halves of the untouched final pair.
            const foldEnd = after.lines[0][2][1];
            assert.equal(right.doc.sliceString(foldEnd - 1, foldEnd + 1), '😀');
        }
        console.log(JSON.stringify({kind: 'edit', name, source: units(source), separator,
            edit: [pos, pos + 1, units(insert)], rawEdit: rawPos,
            before, after, rawBefore: raw(source), rawAfter: raw(rawRight)}));
    }

    // The missing closer is one zero-width error, not a deleted field or item.
    const source = "/*🦀*/\r\npub struct λ<'a, 'b {\r\n  field: &'a str,\r\n}\r\nfn next<T>() {}\r\n";
    const state = open(source, null);
    const expected = raw(source);
    const logicalExpected = logical(state);
    for (const tree of [expected[1], logicalExpected.nodes]) {
        assert.deepEqual(tree.filter(([, term]) => term === 0).map(([, , , from, to]) => to - from), [0]);
        assert(tree.some(([, , name]) => name === 'FieldDeclaration'));
        assert(tree.some(([depth, , name]) => depth === 1 && name === 'FunctionItem'));
    }
    const logicalStrict = parse(rustLanguage.parser, state.doc.toString(), true);
    const repairedState = state.update({changes: {from: logicalStrict.offset, insert: '>'}}).state;
    const restored = logical(repairedState);
    assert(!restored.nodes.some(([, term]) => term === 0));
    const text = state.doc.toString();
    const byteAt = [0];
    let bytes = 0;
    for (const part of source.match(/\r\n|[^]/gu)) {
        if (part.length === 2 && part !== '\r\n') byteAt.push(null);
        bytes += Buffer.byteLength(part);
        byteAt.push(bytes);
    }
    assert.equal(byteAt.length, text.length + 1);
    const byteStages = [text.indexOf('{') - 1, text.indexOf('field') + 5,
        text.indexOf('fn'), text.length].map(cut => {
        const job = rustLanguage.parser.startParse(text);
        if (cut < text.length) job.stopAt(cut);
        let out;
        while (!(out = job.advance())) {}
        return {cut: byteAt[cut], nodes: nodes(out).map(([depth, term, name, from, to]) =>
            [depth, term, name, byteAt[from], byteAt[to]])};
    });
    console.log(JSON.stringify({kind: 'missing-closer-witness', source: units(source),
        raw: expected, logical: logicalExpected, logicalStrict, restored, byteStages,
        byteStrict: byteAt[logicalStrict.offset]}));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
