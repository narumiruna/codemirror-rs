// From the repository root:
// node crates/parity-tests/tests/fixtures/search_regexp_surrogate_property.mjs <archive-root> | diff - crates/parity-tests/tests/fixtures/search_regexp_surrogate_property.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'search-surrogate-property-'));
try {
    const modules = pinnedModules(resolve(process.argv[2]), scratch);
    const {RegExpCursor, SearchQuery, replaceAll, search, setSearchQuery} = await modules.load('@codemirror/search');
    const {EditorState, Text} = await modules.load('@codemirror/state');
    const {EditorView} = await modules.load('@codemirror/view');
    for (const [name, version] of [['@codemirror/search', '6.7.3'], ['@codemirror/state', '6.7.6'], ['@codemirror/view', '6.44.0']]) {
        const pin = modules.pins.get(name);
        assert.equal(pin.version, version);
        console.log(JSON.stringify({kind: 'pin', name, version, integrity: pin.integrity}));
    }

    const doc = '🦀éa\nAK\u2028β';
    const byte = pos => Buffer.byteLength(doc.slice(0, pos));
    for (const [pattern, ignoreCase, from, to] of [
        [String.raw`\p{Surrogate}`, false, 0, doc.length],
        [String.raw`(\p{Cs})|([a\p{gc=Surrogate}])`, true, 0, doc.length],
        [String.raw`(\P{General_Category=Surrogate})`, false, 2, 5],
        [String.raw`([^\p{gc=Cs}])`, true, 0, doc.length],
        [String.raw`[^\P{General_Category=Cs}]`, false, 0, doc.length],
        [String.raw`(\p{Cs}){0}(\P{Cs}+)`, true, 0, doc.length],
        [String.raw`[\P{Surrogate}](\n)`, false, 0, doc.length],
    ]) {
        const cursor = new RegExpCursor(Text.of(doc.split('\n')), pattern, {ignoreCase}, from, to);
        const matches = Array.from(cursor, hit => [byte(hit.from), byte(hit.to), hit.match]);
        console.log(JSON.stringify({kind: 'cursor', pattern, doc, ignoreCase, range: [byte(from), byte(to)], matches}));
    }

    for (const pattern of [String.raw`\p{surrogate}`, String.raw`\P{GC=Cs}`, String.raw`[\p{Cs}-z]`, String.raw`[a-\P{Cs}]`]) {
        assert.throws(() => new RegExpCursor(Text.of([doc]), pattern), SyntaxError);
        console.log(JSON.stringify({kind: 'invalid', pattern, doc}));
    }

    const searchInput = String.raw`(\p{Cs})|(\P{Cs}+\n)(.)`;
    const replace = '[$1][$2][$3]';
    const query = new SearchQuery({search: searchInput, replace, regexp: true});
    assert.ok(query.valid);
    const state = EditorState.create({doc, extensions: search()}).update({effects: setSearchQuery.of(query)}).state;
    let tx;
    assert.ok(replaceAll({state, dispatch(spec) { tx = state.update(spec); }}));
    const changes = [];
    tx.changes.iterChanges((from, to, _newFrom, _newTo, insert) => changes.push([byte(from), byte(to), insert.toString()]));
    const announce = tx.effects.filter(e => e.is(EditorView.announce)).map(e => e.value);
    console.log(JSON.stringify({kind: 'replace', doc, pattern: searchInput, replace, changes, announce, after: tx.newDoc.toString()}));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
