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
    Date.now = () => 0;

    function create(source, separator, strict, extra = []) {
        // Native raw text has LF/CRLF caret boundaries. With explicit LF,
        // syntax still reads CR before LF as content.
        const doc = separator === null || separator === '\n' ? source : Text.of(source.split(/\r?\n/));
        return EditorState.create({doc, extensions: [lezerLanguage.configure({strict}),
            separator === null ? [] : EditorState.lineSeparator.of(separator), extra]});
    }

    function snapshot(state, source, separator) {
        const {units, byteAt} = separator === '\n'
            ? {units: source.length, byteAt: at => Buffer.byteLength(source.slice(0, at))}
            : projectedOffsets(source);
        const tree = ensureSyntaxTree(state, units, 5000);
        assert.equal(tree?.length, units);
        const nodes = [], lines = [];
        let depth = 0;
        tree.iterate({enter(n) { nodes.push([depth++, n.name, byteAt(n.from), byteAt(n.to)]); },
            leave() { --depth; }});
        for (let number = 1; number <= state.doc.lines; number++) {
            const {from, to} = state.doc.line(number);
            const caretEnd = to - Number(separator === '\n' && source.slice(to - 1, to + 1) === '\r\n');
            const fold = foldable(state, from, caretEnd);
            lines.push([byteAt(from), byteAt(caretEnd), getIndentation(state, from),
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
        const unitAt = at => (separator === '\n' ? source.slice(0, at) : source.slice(0, at).replace(/\r\n/g, '\n')).length;
        const edit = {from: unitAt(from), to: unitAt(to), insert: replacement};
        const editedSource = source.slice(0, from) + replacement + source.slice(to);
        const base = create(source, separator, false);
        const before = snapshot(base, source, separator);
        const after = snapshot(base.update({changes: edit}).state, editedSource, separator);
        const strict = create(source, separator, true);
        assert.deepEqual(snapshot(strict, source, separator), before, name);
        assert.deepEqual(snapshot(strict.update({changes: edit}).state, editedSource, separator), after, name);
        assert.deepEqual(snapshot(create(editedSource, separator, false), editedSource, separator), after, name);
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
