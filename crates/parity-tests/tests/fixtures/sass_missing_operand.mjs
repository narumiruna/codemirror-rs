// From the repository root, with Node 22.14+:
// node crates/parity-tests/tests/fixtures/sass_missing_operand.mjs <archive-root>
// Compare stdout with sass_missing_operand.jsonl.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'expected an archive root');
const root = mkdtempSync(join(tmpdir(), 'cm-sass-missing-operand.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {sass, sassCompletionSource} = await load('@codemirror/lang-sass');
    const {EditorState} = await load('@codemirror/state');
    const {ensureSyntaxTree, foldable, getIndentation} = await load('@codemirror/language');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {highlightTree, tagHighlighter, tags} = await load('@lezer/highlight');
    const highlighter = tagHighlighter([
        ...Object.entries(tags).filter(([, tag]) => tag.id != null)
            .map(([className, tag]) => ({tag, class: className})),
        {tag: tags.special(tags.variableName), class: 'variableName.special'},
    ]);

    function snapshot(state, source, errorAt) {
        const {units, byteAt} = projectedOffsets(source);
        const tree = ensureSyntaxTree(state, units, 5000);
        assert.equal(tree?.length, units);
        const nodes = [], errors = [], highlights = [], lines = [];
        let depth = 0;
        tree.iterate({enter(node) {
            const from = byteAt(node.from), to = byteAt(node.to);
            nodes.push([node.name, from, to, depth++]);
            if (node.type.isError) errors.push([node.node.parent.name, from, to]);
        }, leave() { depth--; }});
        assert.deepEqual(errors, errorAt === null ? [] : [['BinaryExpression', errorAt, errorAt]]);
        highlightTree(tree, highlighter, (from, to, tag) => highlights.push([byteAt(from), byteAt(to), tag]));
        for (let n = 1; n <= state.doc.lines; n++) {
            const {from, to} = state.doc.line(n);
            const fold = foldable(state, from, to);
            lines.push([getIndentation(state, from), fold ? [byteAt(fold.from), byteAt(fold.to)] : null]);
        }
        const prefix = 'color: $to';
        const text = state.doc.toString();
        const start = text.indexOf(prefix);
        assert.ok(start >= 0);
        const pos = start + prefix.length;
        const sources = state.languageDataAt('autocomplete', pos);
        assert.deepEqual(sources, [sassCompletionSource]);
        const result = sources[0](new CompletionContext(state, pos, false));
        assert.ok(result);
        const completion = [byteAt(pos), byteAt(result.from),
            result.options.map(({label, type}) => [label, type])];
        return {nodes, highlights, lines, completion};
    }

    function replay(name, indented, marked, operand) {
        const [before, after] = marked.split('§');
        assert.match(after, /^[),]/);
        let source = before + operand + after;
        const support = sass({indented});
        const create = doc => EditorState.create({doc, extensions: support});
        let state = create(source);
        const pos = projectedOffsets(before).units;
        const at = Buffer.byteLength(before);
        function row(change, broken) {
            const expected = snapshot(state, source, broken ? at : null);
            assert.deepEqual(expected, snapshot(create(source), source, broken ? at : null));
            console.log(JSON.stringify({name, indented, source, change, ...expected}));
        }
        function edit(to, insert) {
            const update = state.update({changes: {from: pos, to, insert}});
            const end = projectedOffsets(source).byteAt(to);
            source = projectInput(source, update);
            state = update.state;
            return [at, end, insert];
        }
        row(null, false);
        row(edit(pos + operand.length, ''), true);
        row(edit(pos, operand), false);
    }

    replay('SCSS call closer', false,
        '$tone: red;\n.a {\n  width: fn(1px + §);\n  color: $tone;\n}', '2px');
    replay('SCSS call comma with comment', false,
        '// 😀\r\n$tone: red;\r\n.a {\r\n  width: fn($tone - /* 水 */ §, 2px)\r\n}\r\n.b {\r\n  color: $tone;\r\n}', '1px');
    replay('SCSS nested group closer', false,
        '$tone: red;\n.a {\n  width: fn((1px * §));\n  color: $tone;\n}', '2');
    replay('indented Sass call closer', true,
        '// 😀\r\n$tone: red\r\n.a\r\n  width: fn(1px / §)\r\n  color: $tone\r\n.b\r\n  width: 1px', '2');
} finally {
    rmSync(root, {recursive: true, force: true});
}
