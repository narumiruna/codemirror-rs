// Run from the repository root with a failing curl stub first on PATH:
// node crates/parity-tests/tests/fixtures/search_regexp_captured_backreferences.mjs <archive-root> | diff - crates/parity-tests/tests/fixtures/search_regexp_captured_backreferences.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'search-captured-backreferences-'));
try {
    const modules = pinnedModules(resolve(process.argv[2]), scratch);
    const {RegExpCursor, SearchQuery, replaceAll, search, setSearchQuery} = await modules.load('@codemirror/search');
    const {EditorState} = await modules.load('@codemirror/state');
    for (const [name, version] of [['@codemirror/search', '6.7.3'], ['@codemirror/state', '6.7.6']]) {
        const pin = modules.pins.get(name);
        assert.equal(pin.version, version);
        console.log(JSON.stringify({kind: 'pin', name, version, integrity: pin.integrity}));
    }

    const encoder = new TextEncoder();
    for (const example of [
        {id: 'a captured forward number consumes no text', doc: 'ab aab', pattern: '(a)(\\3)(b)', replace: '[$1/$2/$3]'},
        {id: 'captured forward name and later copy', doc: 'bb b', pattern: '(\\k<n>)(?<n>b)\\2', replace: '[$1/$2]'},
        {id: 'bounded enclosing named reference', doc: 'ab a', pattern: '(?<n>a(\\k<n>b?))', replace: '[$1/$2]'},
        {id: 'forward duplicate slot beside a closed one', doc: 'aa!b', pattern: '(?:(?<n>a)(\\k<n>)|(?<n>b))', replace: '[$1/$2/$3]'},
        {id: 'a later group captures a copy', doc: '🦀 ab ababb abab', pattern: '(ab)(\\1)', replace: '<$2:$1>'},
        {id: 'a parent copies a completed child', doc: '🦀é éé\néé', pattern: '((é)\\2)', replace: '[$1/$2]'},
        {id: 'captured copies can feed later references', doc: '🦀aabab aab aabab', pattern: '(a)(\\1b)(\\2)', replace: '[$3/$2/$1]'},
        {id: 'a following reference copies a group made of references', doc: 'xxxx xxxxx xxxxxx', pattern: '(x)(\\1\\1)\\2', replace: '[$2/$1]'},
        {id: 'case-insensitive copies retain their own source text', doc: 'Kk kk KK', pattern: '(K)(\\1)', replace: '<$2>', ignoreCase: true},
        {id: 'a reference to an unset group consumes nothing', doc: '🦀aa ab ba bb', pattern: '(?:(a)|(b))(\\1\\2)', replace: '[$1:$2:$3]'},
        {id: 'a counted capture keeps its final copy', doc: '🦀aAa aA aAA', pattern: '(a)(\\1){2}', replace: '<$2>', ignoreCase: true},
        {id: 'a copy can follow a line break', doc: '🦀\n🦀 🦀\nX', pattern: '((🦀)\\n(\\2))', replace: '[$3/$2]'},
        {id: 'a backreference outside a capture still works', doc: '🦀éé é', pattern: '(é)\\1', replace: '<$1>'},
        {id: 'a later capture copies a named group', doc: '🦀 ab abab', pattern: '(?<unit>ab)(\\k<unit>)', replace: '<$2:$1>'},
        {id: 'a parent copies a completed child by its decoded name', doc: '🦀é éé', pattern: '((?<\\u0078>é)\\k<x>)', replace: '[$1/$2]'},
        {id: 'a copied capture can be used by name and number', doc: '🦀aababab aabab', pattern: '(?<seed>a)(?<copy>\\k<seed>b)(\\k<copy>\\2)', replace: '[$3/$2/$1]'},
        {id: 'case folding at a named copy preserves source bytes', doc: 'Kk KK KK kk', pattern: '(?<n>K)((?i:\\k<n>))', replace: '<$2>'},
        {id: 'an unset named slot contributes no text', doc: '🦀aa! a! b! bb!', pattern: '(?:(?<x>a)|b)(\\k<x>!)', replace: '[$1:$2]'},
        {id: 'a capture copies the active duplicate name', doc: '🦀aa! a! bb! b! ab!', pattern: '(?:(?<part>a)|(?<part>b))(\\k<part>!)', replace: '[$1:$2:$3]'},
        {id: 'a named copy can follow a line break', doc: '🦀\n🦀 🦀\nX', pattern: '((?<face>🦀)\\n(\\k<face>))', replace: '[$3/$2]'},
    ]) {
        const {id, doc, pattern, replace, ignoreCase = false} = example;
        const query = new SearchQuery({search: pattern, replace, regexp: true, caseSensitive: !ignoreCase});
        assert.ok(query.valid, id);
        const state = EditorState.create({doc, extensions: search()}).update({effects: setSearchQuery.of(query)}).state;
        const byte = at => encoder.encode(doc.slice(0, at)).length;
        const hit = ({from, to, match}) => [byte(from), byte(to), Array.from(match)];
        const matches = Array.from(new RegExpCursor(state.doc, pattern, {ignoreCase}), hit);
        assert.ok(matches.length, id);
        assert.deepEqual(Array.from(query.getCursor(state), hit), matches, id);
        let tx;
        assert.ok(replaceAll({state, dispatch(spec) { tx = state.update(spec); }}), id);
        console.log(JSON.stringify({...example, kind: 'search', matches, after: tx.newDoc.toString()}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
