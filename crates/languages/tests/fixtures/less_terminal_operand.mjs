// From the repository root, run with Node 22.14+ and the pinned archives:
// node crates/languages/tests/fixtures/less_terminal_operand.mjs <archive-root>
// Add --emit to regenerate less_terminal_operand.jsonl.
import assert from 'node:assert/strict';
import {mkdtempSync, readFileSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from '../../../parity-tests/tests/fixtures/editor_line_offsets.mjs';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const cases = [
    ['declaration before a semicolon, after comments',
     '// 😀\r\n@base: 2px;\r\n.a {\r\n\twidth: @base + /* 舟 ; } */\r\n\t  ¦;\r\n\theight: @ba;\r\n}'],
    ['declaration before a block closer and a following rule',
     '@base: 2px;\n.a {\n  width: @base - ¦}\n.b {\n  height: @ba;\n}'],
    ['Less mixin default before a semicolon',
     '@base: 2px;\n.mixin(@value: @base + ¦; @next: 2px) {\n  height: @ba;\n}'],
    ['call argument before a comma',
     '@base: 2px;\n.a {\n  width: fn(@base *¦, 2px);\n  height: @ba;\n}'],
    ['property subscript before a bracket',
     '@base: 2px;\n.a {\n  width: $theme[key + ¦];\n  height: @ba;\n}'],
];

const scratch = mkdtempSync(join(tmpdir(), 'less-terminal-operand-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {less, lessCompletionSource} = await load('@codemirror/lang-less');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {ensureSyntaxTree, foldable, getIndentation, indentUnit} = await load('@codemirror/language');
    const {EditorState} = await load('@codemirror/state');
    globalThis.document = {body: {style: {height: '', minWidth: ''}}};
    const extensions = [less(), indentUnit.of('   '), EditorState.tabSize.of(4)];
    const create = doc => EditorState.create({doc, extensions});

    function snapshot(state, source) {
        const {units, byteAt} = projectedOffsets(source);
        const doc = state.doc.toString();
        assert.equal(doc, source.replaceAll('\r\n', '\n'));
        const tree = ensureSyntaxTree(state, units, 5000);
        assert.ok(tree);
        const nodes = [], lines = [];
        let depth = 0;
        tree.iterate({enter: n => nodes.push([n.name, byteAt(n.from), byteAt(n.to), depth++]),
            leave: () => { depth--; }});
        for (let i = 1; i <= state.doc.lines; i++) {
            const {from, to} = state.doc.line(i), fold = foldable(state, from, to);
            lines.push([byteAt(from), byteAt(to), getIndentation(state, from),
                fold ? [byteAt(fold.from), byteAt(fold.to)] : null]);
        }
        const completions = [...doc.matchAll(/hei(?=ght)|@ba\b/g)].map(match => {
            const pos = match.index + match[0].length;
            const [complete] = state.languageDataAt('autocomplete', pos);
            assert.equal(complete, lessCompletionSource);
            const result = complete(new CompletionContext(state, pos, false));
            assert.ok(result);
            const options = result.options.map(({label, type, apply}) => [label, type, apply ?? null]);
            assert.equal(options[0][0], match[0] === 'hei' ? 'height' : '@base');
            return [byteAt(pos), byteAt(result.from), result.to == null ? null : byteAt(result.to), options];
        });
        return {nodes, lines, completions};
    }

    const insert = '1px';
    const rows = cases.map(([name, marked]) => {
        const cut = marked.indexOf('¦');
        const before = marked.replace('¦', insert), after = marked.replace('¦', '');
        const {units: from, byteAt} = projectedOffsets(marked.slice(0, cut));
        const at = byteAt(from);
        const base = create(before);
        const intact = snapshot(base, before);
        assert.ok(!intact.nodes.some(([kind]) => kind === '⚠'), name);
        const editedState = base.update({changes: {from, to: from + insert.length}}).state;
        const edited = snapshot(editedState, after);
        assert.deepEqual(edited, snapshot(create(after), after), name);
        assert.deepEqual(edited.nodes.filter(([kind]) => kind === '⚠').map(row => row.slice(0, 3)),
            [['⚠', at, at]], name);
        const restored = editedState.update({changes: {from, insert}}).state;
        assert.deepEqual(snapshot(restored, before), intact, name);
        return {name, source: before, change: [at, at + insert.length, insert], intact, edited};
    });
    const actual = rows.map(row => JSON.stringify(row)).join('\n') + '\n';
    if (process.argv.includes('--emit')) process.stdout.write(actual);
    else assert.equal(actual, readFileSync(new URL('./less_terminal_operand.jsonl', import.meta.url), 'utf8'));
} finally {
    delete globalThis.document;
    rmSync(scratch, {recursive: true, force: true});
}
