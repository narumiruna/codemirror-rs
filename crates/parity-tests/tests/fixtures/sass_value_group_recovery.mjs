// From the repository root, with Node 22.14+:
// node crates/parity-tests/tests/fixtures/sass_value_group_recovery.mjs <archive-root> \
//   > crates/parity-tests/tests/fixtures/sass_value_group_recovery.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'expected an archive root');
const root = mkdtempSync(join(tmpdir(), 'cm-sass-value-group.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {sass, sassCompletionSource} = await load('@codemirror/lang-sass');
    const {EditorState} = await load('@codemirror/state');
    const {ensureSyntaxTree, foldable, getIndentation} = await load('@codemirror/language');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {highlightTree, tags} = await load('@lezer/highlight');
    const tagNames = new Map(Object.entries(tags).filter(([, tag]) => typeof tag !== 'function')
        .map(([name, tag]) => [tag.id, name]));
    tagNames.set(tags.special(tags.variableName).id, 'variableName.special');
    const highlighter = {style(found) {
        if (!found.length) return null;
        assert.equal(found.length, 1);
        assert.ok(tagNames.has(found[0].id));
        return tagNames.get(found[0].id);
    }};
    const keys = ['display', 'height', 'color'];
    globalThis.document = {body: {style: Object.fromEntries(keys.map(key => [key, '']))}};
    console.log(JSON.stringify({keys}));

    function snapshot(state, source, probes) {
        const {units, byteAt} = projectedOffsets(source);
        const tree = ensureSyntaxTree(state, units, 5000);
        assert.equal(tree?.length, units);
        const nodes = [], errors = [], highlights = [], lines = [];
        let depth = 0;
        tree.iterate({enter(n) {
            const from = byteAt(n.from), to = byteAt(n.to);
            nodes.push([n.name, from, to, depth++]);
            if (n.type.isError) errors.push([n.node.parent?.name, from, to]);
        }, leave() { depth--; }});
        highlightTree(tree, highlighter, (from, to, tag) => highlights.push([byteAt(from), byteAt(to), tag]));
        for (let n = 1; n <= state.doc.lines; n++) {
            const {from, to} = state.doc.line(n);
            const fold = foldable(state, from, to);
            lines.push([getIndentation(state, from), fold ? [byteAt(fold.from), byteAt(fold.to)] : null]);
        }
        const completion = probes.map(prefix => {
            const text = state.doc.toString();
            const start = text.indexOf(prefix);
            assert.ok(start >= 0 && text.indexOf(prefix, start + 1) === -1, prefix);
            const pos = start + prefix.length;
            const sources = state.languageDataAt('autocomplete', pos);
            assert.deepEqual(sources, [sassCompletionSource]);
            const result = sources[0](new CompletionContext(state, pos, false));
            assert.ok(result?.options.length, prefix);
            return [byteAt(pos), byteAt(result.from), result.to === undefined ? null : byteAt(result.to),
                result.options.map(({label, type}) => [label, type])];
        });
        return {nodes, errors, highlights, lines, completion};
    }

    function replay(caseName, dialect, source, probes, at, parent = 'ParenthesizedValue', boundary = at + 1) {
        const support = sass({indented: dialect === 'indented'});
        const create = doc => EditorState.create({doc, extensions: support});
        let state = create(source);
        const pos = projectedOffsets(source.slice(0, at)).units;
        const byte = projectedOffsets(source).byteAt(pos);
        const missing = Buffer.byteLength(source.slice(0, boundary)) - 1;
        assert.equal(state.sliceDoc(pos, pos + 1), ')');
        function row(name, change, errors) {
            const expected = snapshot(state, source, probes);
            assert.deepEqual(expected, snapshot(create(source), source, probes));
            assert.deepEqual(expected.errors, errors);
            console.log(JSON.stringify({caseName, dialect, name, source, change, ...expected}));
        }
        function edit(to, insert) {
            const update = state.update({changes: {from: pos, to, insert}});
            const end = projectedOffsets(source).byteAt(to);
            source = projectInput(source, update);
            state = update.state;
            return [byte, end, insert];
        }
        row('closed group', null, []);
        row('delete closer', edit(pos + 1, ''), [[parent, missing, missing]]);
        row('restore closer', edit(pos, ')'), []);
    }

    const scss = '// 😀\r\n$tone: red;\r\n.card {\r\n  width: (1px + 2px /* note */);\r\n  display: grid;\r\n  color: $tone;\r\n}';
    const probes = ['  dis', '  color: $to'];
    replay('semicolon', 'scss', scss, probes, scss.indexOf(');'));
    const sassSource = '// 😀\r\n$tone: red\r\n.card\r\n  width: ((1px + 2px))\r\n  display: grid\r\n.next\r\n  color: $tone';
    replay('newline', 'indented', sassSource, probes, sassSource.indexOf('))') + 1);

    const group = '$tone: red;\n.card {\n  width: (1px + 2px /* 水 */)}\n.next {\n  display: grid;\n  color: $tone;\n}';
    replay('group before brace', 'scss', group, probes, group.indexOf(')}'));
    const call = '// 😀\r\n$tone: red;\r\n.card {\r\n  width: fn(inner(1px), $tone)\r\n}\r\n.next {\r\n  display: grid;\r\n  color: $tone;\r\n}';
    replay('call before brace', 'scss', call, probes, call.indexOf(')\r\n}'), 'ArgList', call.indexOf('}'));
    const empty = '$tone: red;\n.card {width: fn()}\n.next {\n  display: grid;\n  color: $tone;\n}';
    replay('empty call before brace', 'scss', empty, probes, empty.indexOf(')}'), 'ArgList');
} finally {
    rmSync(root, {recursive: true, force: true});
}
