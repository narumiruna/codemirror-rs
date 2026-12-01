// From the repository root with Node 26 and local SHA-512 pinned archives:
// node crates/parity-tests/tests/fixtures/search_regexp_unicode_anchors.mjs <archive-root> | diff - crates/parity-tests/tests/fixtures/search_regexp_unicode_anchors.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'search-unicode-anchors-'));
try {
    const modules = pinnedModules(resolve(process.argv[2]), scratch);
    const {RegExpCursor, SearchQuery, replaceAll, search, setSearchQuery} = await modules.load('@codemirror/search');
    const {EditorState, Text, Transaction} = await modules.load('@codemirror/state');
    const {EditorView} = await modules.load('@codemirror/view');
    const pin = modules.pins.get('@codemirror/search');
    assert.equal(pin.version, '6.7.3');
    console.log(JSON.stringify({kind: 'pin', name: pin.name, version: pin.version, integrity: pin.integrity}));

    // Text.of below preserves the raw CR before each LF; EditorState.create
    // in the command case instead treats CRLF as one document separator.
    const cases = [
        {id: 'linewise anchors at both Unicode separators', parts: ['🦀=é\u2028é\u2029🦀\nK'], pattern: '^(.)$'},
        {id: 'folded word boundaries keep source captures', parts: ['ſK\u2028K\u2029aK\u2029ks'],
            pattern: '^\\b([ks]{1,2})\\b$', ignoreCase: true, reject: [0]},
        {id: 'linewise range retains left context and clips the end', parts: ['😀\u2028alfa\u2029beta!'],
            pattern: '^([a-z]{1,4})$', from: 4, to: 12},
        {id: 'scoped anchors respect a nested multiline override', parts: ['A\u2028B\u2029C\nA\u2028B\u2029C'],
            pattern: '(?-m:^(A)|(?m:^(B)$)|(C)$)|^(A)$'},
        {id: 'empty matches on both sides of adjacent separators', parts: ['A\u2028\u2029😀\u2029'],
            pattern: '^|$', reject: [4]},
        {id: 'anchors and consuming atoms see distinct Unicode separators', parts: ['A\u2028B\u2029A\nB\u2029A\u2029B'],
            pattern: '(A)(\\u2028)^(B)$|(\\u2029)|\\sQ'},
        {id: 'anchor match near the first chunk end is retried', parts: [['x', 4998], '\u2028Z\u2029\nZa\u2028Z\u2029'],
            pattern: '^([Z])$|\\sQ'},
        {id: 'an expanded chunk can introduce Unicode separators', parts: ['A\n', ['x', 5010], '\nB\u2028A'],
            pattern: '^([AB])$|\\sQ'},
        {id: 'raw start anchor between CR and LF', parts: ['🦀A\r\né\r\né\né'],
            pattern: '^(\\n)(é)', from: 2, reject: [6]},
        {id: 'raw end anchor between CR and LF', parts: ['🦀A\r\né\r\né\rZ\n'],
            pattern: '(\\r)$(\\n)'},
        {id: 'raw CRLF does not satisfy scoped non-multiline anchors', parts: ['🦀A\r\né'],
            pattern: '(?-m:^(\\n)|(\\r)$(\\n))'},
        {id: 'an expanded chunk can introduce raw CRLF', parts: [['x', 5010], '\n🦀A\r\né'],
            pattern: '^(\\n)(é)'},
    ];
    for (const {id, parts, pattern, ignoreCase = false, reject = [], from = 0, to} of cases) {
        const doc = parts.map(part => typeof part === 'string' ? part : part[0].repeat(part[1])).join('');
        const byte = pos => Buffer.byteLength(doc.slice(0, pos));
        const visits = [];
        const cursor = new RegExpCursor(Text.of(doc.split('\n')), pattern, {ignoreCase, test(from) {
            const index = byte(from);
            visits.push(index);
            return !reject.includes(index);
        }}, from, to ?? doc.length);
        const matches = Array.from(cursor, hit => {
            assert.ok(hit.precise);
            return [byte(hit.from), byte(hit.to), ...hit.match];
        });
        console.log(JSON.stringify({kind: 'cursor', id, parts, pattern, ignoreCase, reject,
            range: [byte(from), byte(to ?? doc.length)], visits, matches}));
    }

    const doc = '🦀A\u2028é\r\nZ\u2029🦀';
    const query = {search: '^(.)(\\n)^(.)$|^(.)$', replace: '[$1$3$4]{$&}'};
    const pinnedQuery = new SearchQuery({...query, regexp: true});
    assert.ok(pinnedQuery.valid);
    const state = EditorState.create({doc, extensions: search()}).update({effects: setSearchQuery.of(pinnedQuery)}).state;
    // The default editor projection treats a complete CRLF as one UTF-16 unit.
    const units = doc.match(/\r\n|[\s\S]/g);
    const byte = pos => Buffer.byteLength(units.slice(0, pos).join(''));
    let tx;
    assert.ok(replaceAll({state, dispatch(spec) { tx = state.update(spec); }}));
    const changes = [];
    tx.changes.iterChanges((from, to, _from, _to, insert) => changes.push([byte(from), byte(to), insert.toString()]));
    const speak = tx.effects.filter(effect => effect.is(EditorView.announce)).map(effect => effect.value);
    console.log(JSON.stringify({kind: 'command', id: 'replace projected ranges and captures', action: 'replace-all',
        parts: [doc], editorLines: true, query, before: [0, 0], expected: {changes, selected: null, speak, scroll: [],
            event: tx.annotation(Transaction.userEvent)}}));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
