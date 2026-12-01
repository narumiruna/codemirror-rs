// From the repository root, with Node 22.14+:
// node crates/parity-tests/tests/fixtures/sass_map_closer.mjs <archive-root> \
//   > crates/parity-tests/tests/fixtures/sass_map_closer.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'expected an archive root');
const root = mkdtempSync(join(tmpdir(), 'cm-sass-map-closer.'));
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
    // Use a deterministic host property list. This replay does not need a browser.
    const keys = ['display', 'color', 'width'];
    globalThis.document = {body: {style: Object.fromEntries(keys.map(key => [key, '']))}};
    console.log(JSON.stringify({keys}));

    function snapshot(state, source, errorAt) {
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
        assert.deepEqual(errors, errorAt === null ? [] : [['Map', errorAt, errorAt]]);
        highlightTree(tree, highlighter, (from, to, tag) => highlights.push([byteAt(from), byteAt(to), tag]));
        for (let n = 1; n <= state.doc.lines; n++) {
            const {from, to} = state.doc.line(n);
            const fold = foldable(state, from, to);
            lines.push([getIndentation(state, from), fold ? [byteAt(fold.from), byteAt(fold.to)] : null]);
        }
        const completion = ['  dis', '  color: $to'].map(prefix => {
            const text = state.doc.toString();
            const start = text.indexOf(prefix);
            assert.ok(start >= 0 && text.indexOf(prefix, start + 1) === -1, prefix);
            const pos = start + prefix.length;
            assert.deepEqual(state.languageDataAt('autocomplete', pos), [sassCompletionSource]);
            const result = sassCompletionSource(new CompletionContext(state, pos, false));
            assert.ok(result?.options.length, prefix);
            return [byteAt(pos), byteAt(result.from), result.to === undefined ? null : byteAt(result.to),
                result.options.map(({label, type}) => [label, type])];
        });
        return {nodes, highlights, lines, completion};
    }

    function replay(caseName, dialect, source, at) {
        const extensions = sass({indented: dialect === 'indented'});
        const create = doc => EditorState.create({doc, extensions});
        let state = create(source);
        const pos = projectedOffsets(source.slice(0, at)).units;
        const byte = projectedOffsets(source).byteAt(pos);
        assert.equal(state.sliceDoc(pos, pos + 1), ')');
        function row(change, errorAt) {
            const expected = snapshot(state, source, errorAt);
            assert.deepEqual(expected, snapshot(create(source), source, errorAt));
            console.log(JSON.stringify({caseName, dialect, source, change, ...expected}));
        }
        function edit(to, insert) {
            const update = state.update({changes: {from: pos, to, insert}});
            const end = projectedOffsets(source).byteAt(to);
            source = projectInput(source, update);
            state = update.state;
            return [byte, end, insert];
        }
        row(null, null);
        row(edit(pos + 1, ''), byte);
        row(edit(pos, ')'), null);
    }

    const scss = '// 😀\r\n$tone: red;\r\n$palette: ("base": $tone, );\r\n.card {\r\n  display: grid;\r\n  color: $tone;\r\n}';
    replay('SCSS trailing comma', 'scss', scss, scss.indexOf(');'));
    const brace = '$tone: red;\n.a { $palette: ( /* note */ )}\n.card {\n  display: grid;\n  color: $tone;\n}';
    replay('SCSS map before brace', 'scss', brace, brace.indexOf(')}'));
    const string = '$tone: red\n$palette: ("base": "水")\n.card\n  display: grid\n  color: $tone';
    replay('indented string value', 'indented', string, string.indexOf(')\n'));
    const indented = '// 😀\r\n$tone: red\r\n.card\r\n  $palette: ("base": ("primary": $tone))\r\n  display: grid\r\n.next\r\n  color: $tone';
    replay('indented nested value', 'indented', indented, indented.indexOf('))') + 1);
} finally {
    rmSync(root, {recursive: true, force: true});
}
