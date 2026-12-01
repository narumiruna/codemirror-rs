// Replay with Node and the directory of SHA-512-pinned npm archives.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'expected a directory of pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'xml-explicit-separator.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {xmlLanguage} = await load('@codemirror/lang-xml');
    const {EditorState, Text} = await load('@codemirror/state');
    const {EditorView, Direction} = await load('@codemirror/view');
    const {bidiIsolates, foldable, forceParsing, getIndentation, syntaxTree} = await load('@codemirror/language');
    const isolation = bidiIsolates({alwaysIsolate: true});
    const [plugin] = isolation;

    function nodes(tree, byteAt) {
        const rows = [];
        let depth = 0;
        tree.iterate({enter(node) { rows.push([depth++, node.type.id, node.name, byteAt(node.from), byteAt(node.to)]); },
            leave() { depth--; }});
        return rows;
    }

    function open(source, separator, strict) {
        // Native Text retains LF and CRLF as breaks even in explicit mode.
        const doc = separator === null ? source : Text.of(source.split(/\r?\n/));
        return EditorState.create({doc, extensions: [xmlLanguage.configure({strict}), isolation,
            separator === null ? [] : EditorState.lineSeparator.of(separator)]});
    }

    function capture(state, source) {
        const {units, byteAt} = projectedOffsets(source);
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, units, 5000));
        state = view.state;
        const tree = syntaxTree(state);
        assert.equal(tree.length, units);
        const lines = [];
        for (let number = 1; number <= state.doc.lines; number++) {
            const {from, to} = state.doc.line(number);
            const fold = foldable(state, from, to);
            lines.push([byteAt(from), byteAt(to), getIndentation(state, from),
                fold ? [byteAt(fold.from), byteAt(fold.to)] : null]);
        }
        const marksView = {...view, textDirection: Direction.LTR, visibleRanges: [{from: 0, to: units}],
            plugin: key => key === plugin ? value : null};
        const value = plugin.create(marksView);
        const [markSource] = state.facet(EditorView.bidiIsolatedRanges);
        const marks = [];
        for (const cursor = markSource(marksView).iter(); cursor.value; cursor.next()) {
            assert.equal(cursor.value.spec.bidiIsolate, null);
            marks.push([byteAt(cursor.from), byteAt(cursor.to)]);
        }
        return [state, {nodes: nodes(tree, byteAt), lines, marks}];
    }

    for (const [name, source, old] of [
        ['attributes after lone CR', '<root\r  note="😀"\r\n  active="真">\n  <child>old</child>\r\n</root>\n', 'old'],
        ['comment', '<root>\r\n  <!-- é\r  😀 old\n  -->\r\n  <child/>\n</root>\r', 'old'],
        ['declaration and CDATA', '<?xml version="1.0"?>\r<root>\r\n  <![CDATA[é\r😀 old\r\n]]>\n</root>\r\n', 'old'],
        ['nested start after lone CR', '<root>\r  <child>\r\n    old\n  </child>\r\n</root>\n', 'old'],
    ]) {
        const from = source.indexOf(old), to = from + old.length, insert = 'changed';
        const byte = at => Buffer.byteLength(source.slice(0, at));
        const unit = at => source.slice(0, at).replaceAll('\r\n', '\n').length;
        const edit = [byte(from), byte(to), insert];
        const edited = source.slice(0, from) + insert + source.slice(to);
        const raw = nodes(xmlLanguage.parser.configure({strict: true}).parse(source), byte);
        for (const separator of [null, '\n', '\r\n', '||']) {
            let expected;
            for (const strict of [false, true]) {
                const [base, before] = capture(open(source, separator, strict), source);
                const change = base.update({changes: {from: unit(from), to: unit(to), insert}});
                const [, after] = capture(change.state, edited);
                assert.deepEqual(after, capture(open(edited, separator, strict), edited)[1]);
                assert(!before.nodes.some(([, , type]) => type === '⚠'));
                assert(!after.nodes.some(([, , type]) => type === '⚠'));
                if (strict) assert.deepEqual([before, after], expected);
                else expected = [before, after];
            }
            const [before, after] = expected;
            console.log(JSON.stringify({name, separator, source, edit, edited, raw, before, after}));
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
