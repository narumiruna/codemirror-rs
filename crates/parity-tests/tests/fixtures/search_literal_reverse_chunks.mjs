// Run from the repository root with downloads blocked:
// node crates/parity-tests/tests/fixtures/search_literal_reverse_chunks.mjs <archive-root> | diff - crates/parity-tests/tests/fixtures/search_literal_reverse_chunks.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'search-literal-reverse-chunks-'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState} = await load('@codemirror/state');
    const {findPrevious, search, SearchQuery, setSearchQuery} = await load('@codemirror/search');
    for (const [name, version] of [['@codemirror/search', '6.7.3'], ['@codemirror/state', '6.7.6'], ['@codemirror/view', '6.44.0']]) {
        const pin = pins.get(name);
        assert.equal(pin.version, version);
        console.log(JSON.stringify({kind: 'pin', name, version, integrity: pin.integrity}));
    }

    for (const {id, prefix = '𝔘ffi', fill = 'x', count, fromStart = false} of [
        {id: 'cut before the supplementary scalar', count: 9998},
        {id: 'cut inside the supplementary scalar', count: 9999},
        {id: 'cut after the supplementary scalar', count: 10000},
        {id: 'cut inside the scalar in the second reverse chunk', count: 19999},
        {id: 'wrapped reverse chunk cuts inside the scalar', count: 9999, fromStart: true},
        {id: 'cut uses logical CRLF units', prefix: '𝔘ffi\r\n', count: 9998},
        {id: 'earlier complete match remains eligible', prefix: '𝔘ffi / 𝔘ffi', count: 9999},
    ]) {
        const source = prefix + fill.repeat(count);
        const doc = source.replaceAll('\r\n', '\n');
        // Convert logical UTF-16 positions while retaining CRLF bytes in Rust.
        const byte = at => {
            const lineBreaks = [...doc.slice(0, at)].filter(ch => ch === '\n').length;
            return Buffer.byteLength(doc.slice(0, at)) + lineBreaks;
        };
        const queryText = '𝔘ﬃ';
        const query = new SearchQuery({search: queryText, caseSensitive: true});
        const at = fromStart ? 0 : doc.length;
        const state = EditorState.create({doc, selection: {anchor: at}, extensions: search()})
            .update({effects: setSearchQuery.of(query)}).state;
        const bounds = ({from, to}) => [byte(from), byte(to)];
        const matches = [...query.getCursor(state)].map(bounds);
        assert.ok(matches.length, id);
        let tx;
        const handled = findPrevious({state, plugin() { return null; }, dispatch(spec) { tx = state.update(spec); }});
        const main = tx?.newSelection.main ?? state.selection.main;
        console.log(JSON.stringify({kind: 'search', id, prefix, fill, count, query: queryText,
            at: byte(at), matches, handled, selection: [byte(main.anchor), byte(main.head)]}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
