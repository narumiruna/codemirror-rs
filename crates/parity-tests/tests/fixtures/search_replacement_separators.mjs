// From the repository root, with curl blocked on PATH:
// node crates/parity-tests/tests/fixtures/search_replacement_separators.mjs <archive-root> | diff - crates/parity-tests/tests/fixtures/search_replacement_separators.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'search-replacement-separators-'));
try {
    const modules = pinnedModules(resolve(process.argv[2]), scratch);
    const {SearchQuery, replaceAll, replaceNext, search, setSearchQuery} = await modules.load('@codemirror/search');
    const {EditorState, Text, Transaction} = await modules.load('@codemirror/state');
    const {EditorView} = await modules.load('@codemirror/view');
    for (const [name, version] of [['@codemirror/search', '6.7.3'], ['@codemirror/state', '6.7.6'], ['@codemirror/view', '6.44.0']]) {
        const pin = modules.pins.get(name);
        assert.equal(pin.version, version);
        console.log(JSON.stringify({kind: 'pin', name, version, integrity: pin.integrity}));
    }

    const literal = {doc: '🦀fox and fox', query: {search: 'fox', replace: '\\r\\nnew\\rline'}};
    // The configured separator only appears after expanding $1.
    const captured = {doc: '🦀x:y | x:y', separator: '::', query: {search: '(x:)(y)', regexp: true, replace: '<$1:🔧>$2'}};
    for (const example of [
        {id: 'default escaped CRLF and CR', ...literal},
        {id: 'default changes map the next selection', ...literal, next: true, selection: [2, 5]},
        {id: 'configured separator formed by a capture', ...captured},
        {id: 'configured changes map the next selection', ...captured, next: true, selection: [2, 5]},
        {id: 'explicit CRLF preserves a lone CR within the line', ...literal, separator: '\r\n'},
        {id: 'literal mode preserves backslashes but still parses the separator', ...literal, separator: '::',
            query: {search: 'fox', replace: '\\n::end\\r', literal: true}},
        {id: 'parse each insertion before applying adjacent edits', doc: 'xx', separator: '::',
            query: {search: 'x', replace: ':'}},
        ...['::', '\r\n', '\n', '\r'].flatMap(separator => [false, true].map(next => ({
            id: `captured content CRLF with ${JSON.stringify(separator)} separator`,
            doc: ['🦀A\r\nB | A\r\nB', 'tail'], separator, next,
            selection: next ? [2, 6] : [0, 0],
            query: {search: 'A(\\r)(\\n)B', regexp: true, replace: '<$2$1/$1$2/$&>'},
        }))),
        // The first replacement has the same bytes. Only LF changes its line boundaries.
        ...['\n', '::'].flatMap(separator => [false, true].map(next => ({
            id: `same-byte capture reinsertion with ${JSON.stringify(separator)} separator`,
            doc: ['🦀A\r\nB | A\r\nB!', 'tail'], separator, next,
            selection: next ? [2, 6] : [0, 0],
            query: {search: '(A\\r\\n)(B)!?', regexp: true, replace: '$1$2'},
        }))),
    ]) {
        const {id, doc, separator, query, next = false, selection = [0, 0]} = example;
        const extensions = [search()];
        if (separator !== undefined) extensions.push(EditorState.lineSeparator.of(separator));
        const spec = new SearchQuery(query);
        assert.ok(spec.valid, id);
        const state = EditorState.create({doc: Array.isArray(doc) ? Text.of(doc) : doc,
            extensions, selection: {anchor: selection[0], head: selection[1]}})
            .update({effects: setSearchQuery.of(spec)}).state;
        const bytes = (text, pos) => Buffer.byteLength(text.slice(0, pos));
        const old = state.doc.toString();
        const before = selection.map(pos => bytes(old, pos));
        let tx;
        assert.ok((next ? replaceNext : replaceAll)({state, dispatch(spec) { tx = state.update(spec); }}), id);
        const after = tx.newDoc.toString();
        const range = range => [bytes(after, range.anchor), bytes(after, range.head)];
        const changes = [], insertLines = [];
        tx.changes.iterChanges((from, to, _newFrom, _newTo, insert) => {
            changes.push([bytes(old, from), bytes(old, to), insert.toString()]);
            insertLines.push(insert.toJSON());
        }, true);
        const announce = tx.effects.filter(e => e.is(EditorView.announce)).map(e => e.value);
        const scroll = tx.effects.filter(e => e.is(EditorView.scrollIntoView(0).type)).map(e => range(e.value.range));
        console.log(JSON.stringify({kind: 'command', id, doc, separator, query, next, before, changes, after,
            output: tx.state.sliceDoc(), lineCount: tx.newDoc.lines, selection: range(tx.newSelection.main), announce,
            scroll, event: tx.annotation(Transaction.userEvent),
            ...(Array.isArray(doc) ? {docChanged: tx.docChanged, insertLines, afterLines: tx.newDoc.toJSON()} : {})}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
