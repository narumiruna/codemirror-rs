// Run with Node and a directory of SHA-512-pinned npm archives.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from '../../../parity-tests/tests/fixtures/editor_line_offsets.mjs';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide a directory of pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'rust-large-struct-recovery.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {rustLanguage} = await load('@codemirror/lang-rust');
    const {EditorState} = await load('@codemirror/state');
    const {foldable, forceParsing, getIndentation, syntaxTree} = await load('@codemirror/language');
    const {highlightTree, tags} = await load('@lezer/highlight');
    const open = doc => EditorState.create({doc, extensions: rustLanguage});
    function capture(state, source) {
        const {units, byteAt} = projectedOffsets(source);
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, units, 5000));
        const tree = syntaxTree(view.state);
        const nodes = [], fields = [], lines = [];
        let depth = 0;
        tree.iterate({enter(node) {
            nodes.push([depth++, node.type.id, node.name, byteAt(node.from), byteAt(node.to)]);
        }, leave() { depth--; }});
        highlightTree(tree, {style: styles => styles.includes(tags.propertyName) ? 'field' : null},
            (from, to) => fields.push([byteAt(from), byteAt(to)]));
        for (let i = 1; i <= view.state.doc.lines; i++) {
            const {from, to} = view.state.doc.line(i);
            const fold = foldable(view.state, from, to);
            lines.push([getIndentation(view.state, from), fold ? [byteAt(fold.from), byteAt(fold.to)] : null]);
        }
        return {nodes, fields, lines};
    }
    const item = "// 🦀\r\npub struct λ<'a, 'b> {\r\n  field: &'a str,\r\n}\r\nfn next<T>() {}\r\n";
    for (const [name, size, padBefore, body] of [
        ['just over the checkpoint limit, early error', 16 * 1024 + 1, false, item],
        ['just over the checkpoint limit, late error', 16 * 1024 + 1, true, item],
        ['at the 128 KiB repair limit, early error', 128 * 1024, false, item],
        ['above the old repair limit, early error', 128 * 1024 + 1, false, item],
        ['above the old repair limit, late error', 240 * 1024, true, item],
        ['at the 128 KiB repair limit, late error after an ambiguous if', 128 * 1024, true,
            'fn pick() { if left && right { 1 } else { 0 } }\r\n' + item],
    ]) {
        const pad = size - Buffer.byteLength(body) - '/**/\r\n'.length + 1;
        const comment = `/*${' '.repeat(pad)}*/\r\n`;
        const full = padBefore ? comment + body : body + comment;
        const at = full.indexOf('> {');
        assert(at >= 0);
        const edit = Buffer.byteLength(full.slice(0, at));
        const pos = projectedOffsets(full.slice(0, at)).units;
        const broken = full.slice(0, at) + full.slice(at + 1);
        assert.equal(Buffer.byteLength(broken), size);
        const start = open(full);
        const edited = start.update({changes: {from: pos, to: pos + 1}}).state;
        const repaired = edited.update({changes: {from: pos, insert: '>'}}).state;
        const before = capture(start, full), after = capture(edited, broken);
        assert.deepEqual(capture(open(broken), broken), after, name);
        assert.deepEqual(capture(repaired, full), before, name);
        assert.deepEqual(after.nodes.filter(([, term]) => term === 0),
            [[3, 0, '⚠', edit + 1, edit + 1]], name);
        assert.equal(after.fields.length, 1, name);
        console.log(JSON.stringify({name, body, size, padBefore, pad, edit, before, after}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
