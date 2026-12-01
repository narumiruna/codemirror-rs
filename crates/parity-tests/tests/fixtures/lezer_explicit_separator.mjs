// With Node 22.14+, pass the directory of SHA-512-pinned npm archives.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'codemirror-lezer-explicit-separator.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {lezerLanguage} = await load('@codemirror/lang-lezer');
    const {EditorState, Text} = await load('@codemirror/state');
    const {ensureSyntaxTree, foldable, getIndentation, indentOnInput} = await load('@codemirror/language');

    function create(source, separator, strict, extra = []) {
        // The native text already has LF/CRLF line boundaries. An explicit
        // separator keeps each lone CR inside its current line.
        const doc = separator === null ? source : Text.of(source.split(/\r?\n/));
        return EditorState.create({doc, extensions: [lezerLanguage.configure({strict}),
            separator === null ? [] : EditorState.lineSeparator.of(separator), extra]});
    }

    function snapshot(state, source) {
        const {units, byteAt} = projectedOffsets(source);
        const tree = ensureSyntaxTree(state, units, 5000);
        assert.equal(tree?.length, units);
        const nodes = [], lines = [];
        let depth = 0;
        tree.iterate({enter(n) { nodes.push([depth++, n.name, byteAt(n.from), byteAt(n.to)]); },
            leave() { --depth; }});
        for (let number = 1; number <= state.doc.lines; number++) {
            const {from, to} = state.doc.line(number);
            const fold = foldable(state, from, to);
            lines.push([byteAt(from), byteAt(to), getIndentation(state, from),
                fold ? [byteAt(fold.from), byteAt(fold.to)] : null]);
        }
        return {nodes, lines};
    }

    for (const [name, source, needle, replacement] of [
        ['line comment', '// 😀\rIgnored { "x" }\r\n@top Main {\r\n  Word\n}\n', 'Ignored', 'Longer'],
        ['literal', 'Rule { "🌒\r字"\n Other\n}\n', '字', '名前'],
        ['nested indent', '  Rule {\r    (Word\r\nNext\n)\n}\n', 'Next', 'Another'],
    ]) for (const separator of [null, '\n', '\r\n', '||']) {
        const from = source.indexOf(needle);
        const to = from + needle.length;
        const byteEdit = [Buffer.byteLength(source.slice(0, from)), Buffer.byteLength(source.slice(0, to)), replacement];
        const edit = {from: source.slice(0, from).replace(/\r\n/g, '\n').length,
            to: source.slice(0, to).replace(/\r\n/g, '\n').length, insert: replacement};
        const editedSource = source.slice(0, from) + replacement + source.slice(to);
        const base = create(source, separator, false);
        const before = snapshot(base, source);
        const after = snapshot(base.update({changes: edit}).state, editedSource);
        const strict = create(source, separator, true);
        assert.deepEqual(snapshot(strict, source), before, name);
        assert.deepEqual(snapshot(strict.update({changes: edit}).state, editedSource), after, name);
        assert.deepEqual(snapshot(create(editedSource, separator, false), editedSource), after, name);
        console.log(JSON.stringify({name, separator, source, byteEdit, editedSource, before, after}));
    }
    for (const [name, source] of [
        ['closer after lone CR', '// 😀\r\nRule {\r    '],
        ['closer on the next logical line', '  Rule {\r    (Word\r\nNext\n)\n    '],
    ]) for (const separator of [null, '||']) {
        let state = create(source, separator, false, indentOnInput());
        const {units, byteAt} = projectedOffsets(source);
        state = state.update({selection: {anchor: units}}).state;
        const input = state.update({...state.replaceSelection('}'), userEvent: 'input.type'});
        const edits = [];
        input.changes.iterChanges((from, to, _fromB, _toB, insert) => {
            edits.push([byteAt(from), byteAt(to), Buffer.from(insert.toString())]);
        });
        let bytes = Buffer.from(source);
        for (const [from, to, insert] of edits.reverse()) {
            bytes = Buffer.concat([bytes.subarray(0, from), insert, bytes.subarray(to)]);
        }
        const result = bytes.toString();
        const caret = projectedOffsets(result).byteAt(input.newSelection.main.head);
        console.log(JSON.stringify({input: true, name, separator, source, result, caret}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
