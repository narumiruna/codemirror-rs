// Run from the repository root with Node 22.14+ and local npm archives:
// node crates/languages/tests/fixtures/markdown_table_stored_whitespace.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'markdown-table-stored-whitespace-'));
try {
    const {pins, installed, load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {EditorState, Text} = await load('@codemirror/state');
    const {DocInput, forceParsing, syntaxTree} = await load('@codemirror/language');
    const {commonmarkLanguage, markdownLanguage} = await load('@codemirror/lang-markdown');
    const {IterMode} = await load('@lezer/common');
    const emit = row => console.log(JSON.stringify(row));
    emit({packages: [...installed.keys()].sort().map(key => {
        const {name, version, integrity, commit} = pins.get(key);
        return {name, version, integrity, commit};
    })});

    function nodes(tree) {
        let depth = 0;
        const rows = [];
        tree.iterate({mode: IterMode.IgnoreMounts,
            enter({name, from, to}) { rows.push([depth++, name, from, to]); },
            leave() { --depth; },
        });
        return rows;
    }
    function snapshot(state, language) {
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, state.doc.length, 5000));
        const result = nodes(syntaxTree(view.state));
        assert.deepEqual(result, nodes(language.parser.parse(new DocInput(state.doc))));
        return result;
    }
    function capture(name, lines, edits = [], dialect = 'extended') {
        const language = dialect === 'extended' ? markdownLanguage : commonmarkLanguage;
        let state = EditorState.create({doc: Text.of(lines), extensions: language});
        const before = snapshot(state, language);
        const steps = edits.map(([line, insert]) => {
            const {from, to} = state.doc.line(line);
            const flat = state.doc.toString();
            state = state.update({changes: {from, to, insert: Text.of(insert)}}).state;
            assert.equal(state.doc.toString(), flat, 'only the line markers change');
            return {line, insert, nodes: snapshot(state, language)};
        });
        if (steps.length) assert.notDeepEqual(steps[0].nodes, before);
        emit({name, dialect, lines, nodes: before, steps});
    }

    const cellEdges = ['| \r**é**\n | 😀 |', '| --- | --- |', '| \r | \n |'];
    capture('content CR and LF belong to table cells', cellEdges);
    capture('CommonMark does not parse a table', cellEdges, [], 'commonmark');
    capture('CRLF alone fills the first header cell', ['|\r\n| B |', '| --- | --- |', '| x | y |']);
    capture('stored quotes and CRLF inside a delimiter cell',
        ['> A | B', '> :---\r\n|\t---:\r ', '> c\r | d\n ', '', 'after']);
    capture('content CR after the final pipe invalidates the delimiter',
        ['| A | B |', '| --- | --- |\r', 'body | row']);
    capture('tabs and spaces after the final pipe also invalidate the delimiter',
        ['| A | B |', '| --- | --- |\t ', 'body | row']);
    capture('content LF is not a delimiter row boundary', ['A | B\n--- | ---', 'body | row']);
    capture('changing only a line marker makes the delimiter valid',
        ['# Before', '', '| é | 😀 |', '| --- | --- |\n', 'body | row', '', '# After'], [
            [4, ['| --- | --- |', '']],
        ]);
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
