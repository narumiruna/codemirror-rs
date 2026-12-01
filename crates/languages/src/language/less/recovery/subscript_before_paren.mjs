// From the repository root, with Node 22.14+:
// node crates/languages/src/language/less/recovery/subscript_before_paren.mjs <archive-root>
// Compare stdout with subscript_before_paren.jsonl. The loader verifies the
// SHA-512 of each package against docs/codemirror-upstream.json.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from '../../../../../parity-tests/tests/fixtures/editor_line_offsets.mjs';
import {pinnedModules} from '../../../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'less-subscript-paren-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {less, lessCompletionSource} = await load('@codemirror/lang-less');
    const {EditorState} = await load('@codemirror/state');
    const {ensureSyntaxTree, foldable, getIndentation} = await load('@codemirror/language');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const support = less();
    const create = doc => EditorState.create({doc, extensions: support});

    function snapshot(state, source) {
        const {units, byteAt} = projectedOffsets(source);
        const doc = state.doc.toString();
        assert.equal(doc, source.replace(/\r\n?/g, '\n'));
        const tree = ensureSyntaxTree(state, units, 5000);
        assert.ok(tree);
        const nodes = [], lines = [];
        let depth = 0;
        tree.iterate({enter: n => nodes.push([n.name, byteAt(n.from), byteAt(n.to), depth++]),
            leave: () => { depth--; }});
        for (let i = 1; i <= state.doc.lines; i++) {
            const {from, to} = state.doc.line(i);
            const fold = foldable(state, from, to);
            lines.push([byteAt(from), byteAt(to), fold && [byteAt(fold.from), byteAt(fold.to)],
                getIndentation(state, from)]);
        }
        const completions = [...doc.matchAll(/@ba\b/g)].map(({index}) => {
            const pos = index + 3;
            return [byteAt(pos), ...[false, true].map(explicit => {
                const result = lessCompletionSource(new CompletionContext(state, pos, explicit));
                assert.ok(result?.options.length);
                return [byteAt(result.from), result.to == null ? null : byteAt(result.to),
                    result.options.map(({label, type}) => [label, type])];
            })];
        });
        return {nodes, lines, completions};
    }

    const block = value => `@base: 1px;\n.a {\n  width: ${value};\n  color: @ba;\n}\n.b { width: @ba; }`;
    for (const [name, marked] of [
        ['parenthesized value', block('(@theme[key¦])')],
        ['empty call subscript', block('fn(@theme[¦])')],
        ['chain at the end of a call', block('fn(red, @theme[key][1 + 2¦])')],
        ['nested call with mixed line endings',
         '// 😀\r\n@base: 1px;\r\n.a {\n  width: fn(other(@theme["😀; ] }" /* ) ] */\r\n  ¦]));\r  color: @ba;\n}\n'],
        ['top-level declaration', '@base: 1px;\n@size: ($theme[@ba¦]) + 3;\n.b { width: @ba; }'],
        ['call literal control', block('url(@theme[key)')],
    ]) {
        const cut = marked.indexOf('¦'), source = marked.replace('¦', '');
        const base = create(source), before = snapshot(base, source);
        assert.ok(!before.nodes.some(([name]) => name === '⚠'));
        if (cut === -1) {
            console.log(JSON.stringify({name, source, before}));
            continue;
        }
        assert.equal(source.slice(cut, cut + 2), '])');
        const from = projectedOffsets(source.slice(0, cut)).units;
        const at = Buffer.byteLength(source.slice(0, cut));
        const after = source.slice(0, cut) + source.slice(cut + 1);
        const editedState = base.update({changes: {from, to: from + 1}}).state;
        const edited = snapshot(editedState, after);
        assert.deepEqual(edited, snapshot(create(after), after), name);
        const errors = edited.nodes.filter(([kind]) => kind === '⚠');
        assert.equal(errors.length, 1, name);
        const error = errors[0], i = edited.nodes.indexOf(error);
        assert.deepEqual(error.slice(0, 3), ['⚠', at, at], name);
        assert.deepEqual(edited.nodes[i + 1], [')', at, at + 1, error[3] - 1], name);
        assert.deepEqual(snapshot(editedState.update({changes: {from, insert: ']'}}).state, source), before, name);
        console.log(JSON.stringify({name, source, before, cut: at, edited}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
