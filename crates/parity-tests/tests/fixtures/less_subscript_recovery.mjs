// From the repository root, with Node 22.14+:
// node crates/parity-tests/tests/fixtures/less_subscript_recovery.mjs <archive-root> \
//   > crates/parity-tests/tests/fixtures/less_subscript_recovery.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'less-subscript-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {less, lessCompletionSource} = await load('@codemirror/lang-less');
    const {EditorState} = await load('@codemirror/state');
    const {ensureSyntaxTree, foldable, getIndentation, IndentContext} = await load('@codemirror/language');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {highlightTree, tagHighlighter, tags} = await load('@lezer/highlight');
    const highlighter = tagHighlighter([
        ...Object.entries(tags).filter(([, tag]) => tag.id != null).map(([cls, tag]) => ({tag, class: cls})),
        {tag: tags.special(tags.variableName), class: 'variableName.special'},
    ]);
    const support = less();
    const create = doc => EditorState.create({doc, extensions: support});

    function snapshot(state, source) {
        const {units, byteAt} = projectedOffsets(source);
        const doc = state.doc.toString();
        assert.equal(doc, source.replace(/\r\n?/g, '\n'));
        const tree = ensureSyntaxTree(state, units, 5000);
        assert.ok(tree);
        const nodes = [], highlights = [], lines = [];
        let depth = 0;
        tree.iterate({enter: n => nodes.push([n.name, byteAt(n.from), byteAt(n.to), depth++]),
                      leave: () => { depth--; }});
        highlightTree(tree, highlighter, (from, to, style) => highlights.push([byteAt(from), byteAt(to), style]));
        for (let i = 1; i <= state.doc.lines; i++) {
            const {from, to} = state.doc.line(i);
            const fold = foldable(state, from, to);
            lines.push([byteAt(from), byteAt(to), fold ? [byteAt(fold.from), byteAt(fold.to)] : null,
                getIndentation(state, from), ...[false, true].map(simulateDoubleBreak =>
                    getIndentation(new IndentContext(state, {simulateBreak: from, simulateDoubleBreak}), from))]);
        }
        const completions = [...doc.matchAll(/@ba\b/g)].map(({index}) => {
            const pos = index + 3;
            return [byteAt(pos), ...[false, true].map(explicit => {
                const result = lessCompletionSource(new CompletionContext(state, pos, explicit));
                assert.ok(result?.options.length);
                assert.ok(result.options.every(option => option.type === 'variable'));
                return [byteAt(result.from), result.to === undefined ? null : byteAt(result.to),
                    result.options.map(option => option.label)];
            })];
        });
        return {nodes, highlights, lines, completions};
    }

    for (const [name, marked] of [
        ['declaration before a semicolon and another declaration',
         '@base: 1px;\n.a {\n  width: @theme[key¦];\n  color: @ba;\n}\n.b { width: @ba; }'],
        ['empty subscript in a top-level declaration',
         '@base: 1px;\n@x: @theme[¦];\n.a {\n  width: @ba;\n}\n'],
        ['nested subscript with quotes and comments under mixed line endings',
         '// 😀\r\n@base: 1px;\r\n.a {\n  width: @theme[@inner["😀; ] }"] /* ; } ] */\r\n  ¦];\n  color: @ba;\r}\n'],
        ['property subscript before a real block closer',
         '@base: 1px;\r\n.a {\r\n  width: $theme[@ba // } ; ]\r\n¦]}\r\n.b {\r\n  color: @ba;\r\n}'],
        ['terminal subscript in a chain',
         '@base: 1px;\n.a {\n  width: @theme[key][1 + 2 ¦];\n  color: @ba;\n}'],
        ['closed subscript in an attribute selector',
         '@base: 1px;\n.a[data-x=@theme[key]] {\n  width: @ba;\n}'],
        ['declaration before a comma',
         '@base: 1px;\n.a { width: @theme[key¦], auto; color: @ba; }'],
        ['call argument before a comma',
         '@base: 1px;\n.a { width: fn(@theme[@ba¦], 2px); color: @ba; }'],
        ['binary call argument before a comma',
         '@base: 1px;\n.a { width: fn(1 + @theme[key¦], 2px); color: @ba; }'],
        ['mixin declaration before a comma',
         '@base: 1px;\n.mixin(@theme[key¦], 2px) { width: @ba; }'],
        ['mixin declaration before a closing parenthesis',
         '@base: 1px;\n.mixin(@theme[key¦]) { width: @ba; }'],
        ['mixin inclusion before a comma',
         '@base: 1px;\n.a { .mixin(@theme[key¦], 2px); color: @ba; }'],
        ['parenthesized media subscript',
         '@base: 1px;\n@media (@theme[key¦]) { .a { width: @ba; } }'],
        ['media subscript before a real block',
         '@base: 1px;\n@media @theme[key \r\n  ¦]{\n  .a { width: @ba; }\n}'],
        ['media subscript before a comma',
         '@base: 1px;\n@media @theme[key¦], print { .a { width: @ba; } }'],
        ['call argument after a comment in a Unicode line',
         '// 😀\r\n@base: 1px;\r\n.a { width: fn(@theme["舟" /* fake ], */\r\n  ¦], 2px); color: @ba; }'],
        ['existing subscript recovery at EOF', '@base: 1px;\n@x: @theme[key'],
        ['two declaration subscripts in one block',
         '@base: 1px;\n.a { width: @theme[key¦]; color: @other[key¦]; height: @ba; }'],
        ['two subscripts in separate blocks with mixed endings',
         '// 😀\r\n@base: 1px;\r.a { width: @theme["舟"¦]; }\n.b { width: @other[key¦]; color: @ba; }'],
        ['three subscripts across argument, declaration and media boundaries',
         '@base: 1px;\n.a { width: fn(@x[key¦], 2px); color: @y[key¦]; }\n@media (@z[key¦]) { .b { width: @ba; } }'],
    ]) {
        const cuts = [...marked.matchAll(/¦/g)].map(({index}, removed) => index - removed);
        const source = marked.replaceAll('¦', '');
        const base = create(source);
        const before = snapshot(base, source);
        if (!cuts.length) {
            console.log(JSON.stringify({name, source, before}));
            continue;
        }
        const {byteAt} = projectedOffsets(source);
        const from = cuts.map(cut => {
            assert.equal(source[cut], ']');
            return projectedOffsets(source.slice(0, cut)).units;
        });
        const after = marked.replaceAll('¦]', '');
        const editedState = base.update({changes: from.map(from => ({from, to: from + 1}))}).state;
        const edited = snapshot(editedState, after);
        assert.deepEqual(edited, snapshot(create(after), after), name);
        const positions = from.map(byteAt);
        const errors = edited.nodes.filter(([kind]) => kind === '⚠');
        assert.deepEqual(errors.map(row => row.slice(0, 3)), positions.map((at, i) => ['⚠', at - i, at - i]), name);
        for (const [i, error] of errors.entries()) {
            const next = edited.nodes[edited.nodes.indexOf(error) + 1];
            const delimiter = next[0] === 'Block' ? edited.nodes[edited.nodes.indexOf(next) + 1] : next;
            assert.equal(delimiter[0], after[cuts[i] - i], name);
        }
        const restored = editedState.update({changes: from.map((at, i) => ({from: at - i, insert: ']'}))}).state;
        assert.deepEqual(snapshot(restored, source), before, name);
        const edit = positions.length === 1 ? {cut: positions[0]} : {cuts: positions};
        console.log(JSON.stringify({name, source, before, ...edit, edited}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
