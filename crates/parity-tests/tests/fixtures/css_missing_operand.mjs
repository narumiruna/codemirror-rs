// From the repository root, with Node 22.14+:
// node crates/parity-tests/tests/fixtures/css_missing_operand.mjs <archive-root>
// Compare stdout with css_missing_operand.jsonl.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'expected an archive root');
const root = mkdtempSync(join(tmpdir(), 'cm-css-missing-operand.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {css, cssLanguage, cssCompletionSource} = await load('@codemirror/lang-css');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {ensureSyntaxTree, foldable, getIndentation} = await load('@codemirror/language');
    const {EditorState} = await load('@codemirror/state');
    const {highlightTree, tagHighlighter, tags} = await load('@lezer/highlight');
    globalThis.document = {body: {style: {width: '', color: ''}}};
    const highlighter = tagHighlighter(Object.entries(tags)
        .filter(([, tag]) => tag.id != null).map(([className, tag]) => ({tag, class: className})));
    const sheet = css();
    const styles = [cssLanguage.configure({top: 'Styles'}), sheet.support];

    function snapshot(state, source, errorAt, positions) {
        const {units, byteAt} = projectedOffsets(source);
        const tree = ensureSyntaxTree(state, units, 5000);
        assert.equal(tree?.length, units);
        const nodes = [], errors = [], highlights = [], lines = [];
        let depth = 0;
        tree.iterate({enter(node) {
            const from = byteAt(node.from), to = byteAt(node.to);
            nodes.push([node.name, from, to, depth++]);
            if (node.type.isError) errors.push([node.node.parent?.name, from, to]);
        }, leave() { depth--; }});
        assert.deepEqual(errors, errorAt === null ? [] : [['BinaryExpression', errorAt, errorAt]]);
        highlightTree(tree, highlighter, (from, to, tag) => highlights.push([byteAt(from), byteAt(to), tag]));
        for (let n = 1; n <= state.doc.lines; n++) {
            const {from, to} = state.doc.line(n);
            const fold = foldable(state, from, to);
            lines.push([byteAt(from), byteAt(to), getIndentation(state, from),
                fold ? [byteAt(fold.from), byteAt(fold.to)] : null]);
        }
        const completions = positions.map(pos => [byteAt(pos), ...[false, true].map(explicit => {
            const result = cssCompletionSource(new CompletionContext(state, pos, explicit));
            if (!result) return null;
            const {from, to, options} = result;
            return [byteAt(from), to === undefined ? null : byteAt(to), options.length,
                options.slice(0, 2).map(({label, type, apply}) => [label, type, apply ?? null])];
        })]);
        return {nodes, highlights, lines, completions};
    }

    function replay(name, inline, marked, value) {
        const [before, after] = marked.split('§');
        assert.ok(after.startsWith(')') || after.startsWith(','));
        let source = before + value + after;
        const create = doc => EditorState.create({doc, extensions: inline ? styles : sheet});
        let state = create(source);
        const pos = projectedOffsets(before).units;
        const at = Buffer.byteLength(before);
        function row(change, broken) {
            const text = state.doc.toString();
            const positions = [pos - 1, pos + (broken ? 0 : value.length)];
            for (const word of ['var(--to', 'color:']) {
                const start = text.indexOf(word);
                if (start !== -1) positions.push(start + word.length - Number(word.endsWith(':')));
            }
            const expected = snapshot(state, source, broken ? at : null, positions);
            assert.deepEqual(expected, snapshot(create(source), source, broken ? at : null, positions));
            console.log(JSON.stringify({name, inline, source, change, ...expected}));
        }
        function edit(to, insert) {
            const update = state.update({changes: {from: pos, to, insert}});
            const end = projectedOffsets(source).byteAt(to);
            source = projectInput(source, update);
            state = update.state;
            return [at, end, insert];
        }
        row(null, false);
        row(edit(pos + value.length, ''), true);
        row(edit(pos, value), false);
    }

    replay('inline EOF', true, 'width: calc(1px +  §)', '2px');
    replay('inline comma', true, 'width: max(1px -  §, 4px); color: red;', '2px');
    replay('nested call and following declarations', false,
        'a {\r\n  width: clamp(1px, calc(2px * /*😀*/  §), 3px);\r\n  --tone: red;\r\n  color: var(--tone);\r\n}', '2');
    replay('parenthesized custom property', false,
        'a {\n  --tone: (1px +  §)\n}\nb { color: var(--tone); }', '2px');
    replay('comment and inline custom property', true,
        'width: calc(1px / /*猫*/  §); --tone: red; color: var(--tone);', '2');
} finally {
    rmSync(root, {recursive: true, force: true});
}
