// Replay with Node and the directory of SHA-512-pinned npm archives.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'expected a directory of pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'lezer-viewport-line-separator.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {lezerLanguage} = await load('@codemirror/lang-lezer');
    const {NodeProp} = await load('@lezer/common');
    const {EditorState, Text} = await load('@codemirror/state');
    const {EditorView, Direction} = await load('@codemirror/view');
    const {bidiIsolates, foldNodeProp, foldable, forceParsing, getIndentation, indentNodeProp, syntaxTree} = await load('@codemirror/language');
    Date.now = () => 0;
    const isolation = bidiIsolates({alwaysIsolate: true});
    const [plugin] = isolation;

    function nodes(tree, byteAt) {
        const rows = [];
        let depth = 0;
        tree.iterate({enter(node) { rows.push([depth++, node.type.id, node.name, byteAt(node.from), byteAt(node.to)]); },
            leave() { depth--; }});
        return rows;
    }

    const configured = [
        NodeProp.isolate.add({Literal: 'auto'}),
        indentNodeProp.add({Body(context) {
            assert.equal(context.state.sliceDoc(context.node.from, context.node.from + 1), '{');
            return context.baseIndent + 7;
        }}),
        foldNodeProp.add({Body(node) {
            return node.firstChild.to < node.lastChild.from ?
                {from: node.firstChild.to, to: node.lastChild.from} : null;
        }}),
    ];
    function open(source, separator, strict, custom) {
        // Explicit LF keeps CR in the parser input, but native caret geometry
        // still treats CRLF as one break.
        const doc = separator === null || separator === '\n' ? source : Text.of(source.split(/\r?\n/));
        return EditorState.create({doc, extensions: [lezerLanguage.configure({strict, props: custom ? configured : []}), isolation,
            separator === null ? [] : EditorState.lineSeparator.of(separator)]});
    }

    function capture(state, source, separator) {
        const {units, byteAt} = separator === '\n'
            ? {units: source.length, byteAt: at => Buffer.byteLength(source.slice(0, at))}
            : projectedOffsets(source);
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, units, 5000));
        state = view.state;
        const tree = syntaxTree(state);
        assert.equal(tree.length, units);
        const lines = [];
        for (let number = 1; number <= state.doc.lines; number++) {
            const {from, to} = state.doc.line(number);
            const caretEnd = to - Number(separator === '\n' && source.slice(to - 1, to + 1) === '\r\n');
            const fold = foldable(state, from, caretEnd);
            lines.push([byteAt(from), byteAt(caretEnd), getIndentation(state, from),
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
        ['comment in body', '@top Main {\r\n  // 胡😀\r  "hidden"\r\n  "old"\n}\r\n', 'old'],
        ['comment in tokens', '@tokens {\n  word { @asciiLetter+ }\r  // 😀\r  skipped { "x" }\r\n  visible { "old" }\n}\r\n', 'old'],
        ['nested expression', '@top Main {\r  ("a" |\r\n    "old"\n  )\r\n}\n', 'old'],
    ]) {
        const from = source.indexOf(old), to = from + old.length, insert = 'changed';
        const byte = at => Buffer.byteLength(source.slice(0, at));
        const unit = (at, separator) => (separator === '\n' ? source.slice(0, at) : source.slice(0, at).replaceAll('\r\n', '\n')).length;
        const edit = [byte(from), byte(to), insert];
        const edited = source.slice(0, from) + insert + source.slice(to);
        const raw = nodes(lezerLanguage.parser.configure({strict: true}).parse(source), byte);
        for (const separator of [null, '\n', '\r\n', '||']) for (const custom of [false, true]) {
            let expected;
            for (const strict of [false, true]) {
                const [base, before] = capture(open(source, separator, strict, custom), source, separator);
                const change = base.update({changes: {from: unit(from, separator), to: unit(to, separator), insert}});
                const [, after] = capture(change.state, edited, separator);
                assert.deepEqual(after, capture(open(edited, separator, strict, custom), edited, separator)[1]);
                assert(!before.nodes.some(([, , type]) => type === '⚠'));
                assert(!after.nodes.some(([, , type]) => type === '⚠'));
                if (strict) assert.deepEqual([before, after], expected);
                else expected = [before, after];
            }
            const [before, after] = expected;
            console.log(JSON.stringify({name, separator, custom, source, edit, edited, raw, before, after}));
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
