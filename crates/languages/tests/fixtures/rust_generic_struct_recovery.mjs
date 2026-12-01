// Run with Node and a directory of SHA-512-pinned npm archives.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from '../../../parity-tests/tests/fixtures/editor_line_offsets.mjs';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'usage: node rust_generic_struct_recovery.mjs <archive directory>');
const scratch = mkdtempSync(join(tmpdir(), 'rust-generic-struct-recovery.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {rust} = await load('@codemirror/lang-rust');
    const {EditorState} = await load('@codemirror/state');
    const {foldable, getIndentation, syntaxTree} = await load('@codemirror/language');
    const {highlightTree, tags} = await load('@lezer/highlight');
    const extensions = rust();
    for (const [name, marked] of [
        ['lifetime params followed by another generic struct', "struct A<'a, 'b§> {}\nstruct B<'c,> {}"],
        ['field list, CRLF and astral text', "// 🦀\r\npub struct λ<'a, 'b§> {\r\n  field: &'a str,\r\n}\r\nfn next<T>() {}"],
        ['brace on a new line after a skipped comment', "struct A<'a, 'b /* 🦀 */§>\n{\n  field: &'a str,\n}\nstruct B;"],
        ['inside another item', "fn outer() {\n  struct A<'a, 'b§> {\n    field: &'a str,\n  }\n  struct B<T> {}\n}"],
        ['const parameter with a block default', 'struct A<const N: usize = { 2 }§> {\n  bytes: [u8; N],\n}\nstruct B;'],
        ['isolated lifetime params at EOF', "struct A<'a, 'b§> {}"],
    ]) {
        const [left, right] = marked.split('§>');
        const position = projectedOffsets(left).units;
        const full = left + '>' + right, broken = left + right;
        const initial = EditorState.create({doc: full, extensions});
        const edited = initial.update({changes: {from: position, to: position + 1}}).state;
        const restored = edited.update({changes: {from: position, insert: '>'}}).state;
        function snapshot(state, source) {
            const {byteAt} = projectedOffsets(source);
            const tree = syntaxTree(state), nodes = [], fields = [], lines = [];
            let depth = 0;
            tree.iterate({enter(node) {
                nodes.push([depth++, node.name, byteAt(node.from), byteAt(node.to)]);
            }, leave() { depth--; }});
            highlightTree(tree, {style: styles => styles.includes(tags.propertyName) ? 'field' : null},
                (from, to) => fields.push([byteAt(from), byteAt(to)]));
            for (let i = 1; i <= state.doc.lines; i++) {
                const {from, to} = state.doc.line(i);
                const fold = foldable(state, from, to);
                lines.push([getIndentation(state, from) ?? null, fold ? [byteAt(fold.from), byteAt(fold.to)] : null]);
            }
            return {nodes, fields, lines};
        }
        const before = snapshot(initial, full), after = snapshot(edited, broken);
        assert.deepEqual(snapshot(EditorState.create({doc: broken, extensions}), broken), after, name);
        assert.deepEqual(snapshot(restored, full), before, name);
        assert.equal(before.nodes.filter(node => node[1] === '⚠').length, 0, name);
        assert.equal(after.nodes.filter(node => node[1] === '⚠').length, 1, name);
        console.log(JSON.stringify({name, full, edit: Buffer.byteLength(left), before, after}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
