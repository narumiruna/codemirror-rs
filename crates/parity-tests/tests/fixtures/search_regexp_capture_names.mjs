// Replay from the repository root with Node 26 and a failing curl stub first on PATH:
// node crates/parity-tests/tests/fixtures/search_regexp_capture_names.mjs <archive-root> | diff - crates/parity-tests/tests/fixtures/search_regexp_capture_names.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'search-regexp-capture-names-'));
try {
    const modules = pinnedModules(resolve(process.argv[2]), scratch);
    const {SearchQuery, replaceAll, search, setSearchQuery} = await modules.load('@codemirror/search');
    const {EditorState} = await modules.load('@codemirror/state');
    for (const [name, version] of [['@codemirror/search', '6.7.3'], ['@codemirror/state', '6.7.6']]) {
        const pin = modules.pins.get(name);
        assert.equal(pin.version, version);
        console.log(JSON.stringify({kind: 'pin', name, version, integrity: pin.integrity}));
    }
    for (const example of [
        {id: 'dollar name with an unbounded body', doc: '🦀ab cc', pattern: '(?<$term>[a-z]+)', replace: '<$1>'},
        {id: 'fixed escapes keep opening-order capture numbers', doc: '🦀ab cb a',
            pattern: String.raw`(?<\u0061>a)?(?<b\u0031>b)`, replace: '<$1:$2:$&:$<a>>'},
        {id: 'braced and paired escape spellings in names', doc: '🦀éα αé',
            pattern: String.raw`(?<\u{10400}>é)(?<\uD801\uDC01>α)`, replace: '<$2$1>'},
        {id: 'joiners are valid after the first character', doc: '🦀βa a',
            pattern: '(?<β\u200c\u200d>β)?(a)', replace: '[$1/$2]'},
        {id: 'bounded named backreference resolves the decoded name', doc: '🦀aa ab bb',
            pattern: String.raw`(?<\u0024>[ab])\k<$>`, replace: '[$1]'},
        {id: 'an escaped closing angle ends the name', doc: '🦀>x xx>',
            pattern: String.raw`(?<a\u003E>x)|(?<b>x)\k<b\u003E>`, replace: '[$1/$2]'},
        {id: 'ordinary names and a literal header are unaffected', doc: '🦀(?<az',
            pattern: String.raw`\(\?<(?<word>[a-z]+)`, replace: '[$1]'},
    ]) {
        const {id, doc, pattern, replace} = example;
        const query = new SearchQuery({search: pattern, regexp: true, replace});
        assert.ok(query.valid, id);
        const state = EditorState.create({doc, extensions: search()})
            .update({effects: setSearchQuery.of(query)}).state;
        const byte = at => Buffer.byteLength(doc.slice(0, at));
        const matches = Array.from(query.getCursor(state), ({from, to, match}) => [byte(from), byte(to), ...match]);
        let tx;
        assert.ok(replaceAll({state, dispatch(spec) { tx = state.update(spec); }}), id);
        console.log(JSON.stringify({...example, kind: 'search', matches, after: tx.newDoc.toString()}));
    }
    for (const pattern of [
        '(?<a>x)(?<a>y)', String.raw`(?<a>x)(?<\u0061>y)`, '(?<a-b>x)', '(?<1a>x)',
        '(?<\u200ca>x)', String.raw`(?<\u{+61}>x)`, String.raw`(?<\u003E>x)`,
        String.raw`(?<\uD801>x)`, String.raw`(?<a>x)\k<\u003E>`, String.raw`(?<a\u002D>x)`,
    ]) {
        assert.equal(new SearchQuery({search: pattern, regexp: true}).valid, false, pattern);
        console.log(JSON.stringify({kind: 'invalid', pattern}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
