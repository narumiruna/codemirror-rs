// node crates/parity-tests/tests/fixtures/lezer_grammar_explicit_text_lines.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

function explicitOffsets(source) {
    const offsets = new Map([[0, 0]]);
    let units = 0, byte = 0;
    for (const ch of source) offsets.set(units += ch.length, byte += Buffer.byteLength(ch));
    return {units, byteAt(at) {
        assert.ok(offsets.has(at), `expected a UTF-8 boundary at ${at}`);
        return offsets.get(at);
    }};
}

const scratch = mkdtempSync(join(tmpdir(), 'lezer_grammar_explicit_text_lines-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {lezerLanguage} = await load('@codemirror/lang-lezer');
    const {EditorState, Text} = await load('@codemirror/state');
    const {ensureSyntaxTree, foldable, getIndentation} = await load('@codemirror/language');

    function snapshot(state, source, separator) {
        const {units, byteAt} = (separator === null ? projectedOffsets : explicitOffsets)(source);
        const tree = ensureSyntaxTree(state, units, 5000);
        assert.equal(tree?.length, units);
        assert.equal(state.doc.toString(), separator === null ? source.replace(/\r\n?/g, '\n') : source);
        const nodes = [], lines = [];
        let depth = 0;
        tree.iterate({enter(node) { nodes.push([depth++, node.name, byteAt(node.from), byteAt(node.to)]); },
            leave() { --depth; }});
        for (let number = 1; number <= state.doc.lines; number++) {
            const {from, to} = state.doc.line(number);
            const fold = foldable(state, from, to);
            lines.push([byteAt(from), byteAt(to), getIndentation(state, from),
                fold ? [byteAt(fold.from), byteAt(fold.to)] : null]);
        }
        return {nodes, lines};
    }

    for (const [name, separator, input, needle, replacement] of [
        ['CR before logical LF', '::', '// 😀 prefix\r::@top Main {\r::  Word::}::Tail {}', 'prefix\r', 'prefix'],
        ['CRLF, LF, and lone CR inside a line', '||', '// 😀a\r\n  Rule {\n    (\r    Word||    More||)||}||Tail {}', 'Tail', 'LongerTail'],
        ['raw CRLF and lone CR', null, '// 😀 prefix\r\n@top Main {\r\n  Word\r}\nTail { "🦀" }', 'Tail', 'LongerTail'],
    ]) {
        const flatten = source => separator === null ? source : source.split(separator).join('\n');
        const at = input.indexOf(needle);
        assert.ok(at >= 0);
        const editedInput = input.slice(0, at) + replacement + input.slice(at + needle.length);
        const source = flatten(input), editedSource = flatten(editedInput);
        const prefix = flatten(input.slice(0, at));
        const byteFrom = Buffer.byteLength(prefix);
        const edit = [byteFrom, byteFrom + Buffer.byteLength(needle), replacement];
        const from = separator === null ? prefix.replace(/\r\n?/g, '\n').length : prefix.length;
        let expected;
        for (const strict of [false, true]) {
            const language = lezerLanguage.configure({strict});
            const extensions = [language, separator === null ? [] : EditorState.lineSeparator.of(separator)];
            const state = EditorState.create({doc: input, extensions});
            const changes = {from, to: from + needle.length, insert: replacement};
            const before = snapshot(state, source, separator);
            const after = snapshot(state.update({changes}).state, editedSource, separator);
            assert.deepEqual(snapshot(EditorState.create({doc: editedInput, extensions}), editedSource, separator), after);
            if (separator !== null) {
                const structured = EditorState.create({doc: Text.of(input.split(separator)), extensions: language});
                assert.deepEqual(snapshot(structured, source, separator), before);
                assert.deepEqual(snapshot(structured.update({changes}).state, editedSource, separator), after);
            }
            if (strict) assert.deepEqual({before, after}, expected, name);
            else expected = {before, after};
        }
        console.log(JSON.stringify({name, separator, input, source, edit, editedSource, ...expected}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
