// Run from the repository root with Node 26, local npm archives, and a failing
// curl stub first on PATH to disable the loader's download fallback:
// node crates/parity-tests/tests/fixtures/search_regexp_repeated_captures.mjs <archive-root> | diff - crates/parity-tests/tests/fixtures/search_regexp_repeated_captures.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'search-regexp-repeated-captures-'));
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
        ...[0,9,11,13].map(tail => ({
            id: `a mandatory capture is read twice, trailing length ${tail}`,
            pattern: String.raw`OK|^${'(a+)'.repeat(8)}(b|c)\9\1\2\3\4\5\6\7\8\1$`,
            raw: 'OK\n' + 'a'.repeat(10) + 'bb' + 'a'.repeat(tail), replace: '[$1:$2:$9]',
        })),
        {id: 'the last alternative clears the other capture', raw: '🦀ac ab cc bc\r\nca',
            pattern: '(?:([ab])|(c)){2}', replace: '[$1/$2]'},
        {id: 'a missing optional subgroup clears its earlier value', raw: '🦀abcb BCAb',
            pattern: '((a)?[bc]){2}', replace: '<$1/$2>'},
        {id: 'a lazy repeat can backtrack to a second iteration', raw: '🦀ab! b! bb!\r\n',
            pattern: '(?:(a)|b){1,2}?!', replace: '{$1}'},
        {id: 'a projected CRLF clears the previous capture', raw: '🦀a\r\n a\r\r\n!',
            pattern: '(?:([a])|\\n){2}', replace: '[$1:$&]'},
        {id: 'an explicit LF separator preserves raw CRLF in captures', raw: '🦀a\r\n a\r\n\r\n!',
            separator: '\n', pattern: '(?:([a])|\\r\\n){2}', replace: '[$1]'},
        {id: 'a one-iteration control keeps normal optional captures', raw: '🦀b ab\r\n',
            pattern: '((a)?b){1}', replace: '[$1/$2]'},
        {id: 'a trailing zero-count capture keeps its number', raw: '🦀a é a\r\nαa',
            pattern: 'a(é){0}', replace: '<$0/$1/$01/$12/$2/$&>'},
        {id: 'a skipped group between live groups keeps its number', raw: '🦀ab\r\nab aéb',
            pattern: '(a)(é){0,0}(b)', replace: '[$3/$2/$1]'},
        {id: 'zero repetitions skip all nested captures', raw: '🦀a é a\rkeep',
            pattern: 'a(?:((é))(𝄞)){00}', replace: '<$1/$2/$3/$4>'},
        {id: 'a skipped named group follows a projected break', raw: '🦀a\r\nb a\rc\na\nZ',
            pattern: 'a\\n(?<skipped>é){00,00}', replace: '<$1:$&>'},
        {id: 'scopes and a literal parenthesis do not add capture numbers', raw: '🦀A( a(',
            pattern: '(?i:([a]))(?<never>b){0}(?:[(])', replace: '<$1/$2/$3>'},
        {id: 'the existing assertion matcher skips a zero-count capture', raw: '🦀ab xb ab',
            pattern: '(?<=a)(é){0}b', replace: '[$1]'},
        {id: 'an unbounded sibling retains a zero-count capture slot', raw: '🦀abbb aéb ab\r\nabb',
            pattern: 'a(é){0}b+', replace: '<$1/$12/$2/$&>'},
        {id: 'linear capture numbering keeps skipped middle and trailing slots', raw: '🦀abbb ab',
            pattern: '(?<first>a)(?<skipped>é){0,0}(b+)(z){0}', replace: '[$4/$3/$2/$1/$5]'},
        {id: 'an over-budget sibling retains nested zero-count slots', raw: `🦀a${'b'.repeat(17)}\r\na${'b'.repeat(18)}`,
            pattern: 'a(?:((é))(𝄞)){00}b{17}', replace: '<$1/$2/$3/$4>'},
        {id: 'an impossible alternative retains its capture slots', raw: '🦀abbb ab',
            pattern: '(a)(b+)|([])(c)', replace: '[$1/$2/$3/$4/$5]'},
        {id: 'a projected break and an unbounded sibling keep zero-count slots', raw: '🦀abb\r\n ab\rabbb\n',
            pattern: '(ab+)\\n(?<never>é){00,00}', replace: '<$1/$2>'},
    ]) {
        const {id, raw, separator, pattern, replace} = example;
        const cuts = new Map([[0, 0]]);
        let pos = 0;
        for (const {0: token, index} of raw.matchAll(separator ? /./gsu : /\r\n|./gsu)) {
            pos += !separator && token === '\r\n' ? 1 : token.length;
            cuts.set(pos, index + token.length);
        }
        const index = at => {
            assert.ok(cuts.has(at), `${id}: invalid source boundary ${at}`);
            return cuts.get(at);
        };
        const byte = at => Buffer.byteLength(raw.slice(0, index(at)));
        const extensions = [search()];
        if (separator) extensions.push(EditorState.lineSeparator.of(separator));
        const query = new SearchQuery({search: pattern, replace, regexp: true});
        assert.ok(query.valid, id);
        const state = EditorState.create({doc: raw, extensions})
            .update({effects: setSearchQuery.of(query)}).state;
        // Capture zero is the original source slice. The subgroup patterns
        // below do not contain projected line breaks.
        const hit = ({from, to, match}) => [byte(from), byte(to), raw.slice(index(from), index(to)), ...match.slice(1)];
        const matches = Array.from(query.getCursor(state), hit);
        const next = hit(query.create().nextMatch(state, 0, 0));
        const previous = hit(query.create().prevMatch(state, 0, 0));
        let tx;
        assert.ok(replaceAll({state, dispatch(spec) { tx = state.update(spec); }}), id);
        const changes = [];
        let after = '', last = 0;
        tx.changes.iterChanges((from, to, _newFrom, _newTo, insert) => {
            after += raw.slice(last, index(from)) + insert.toString();
            last = index(to);
            changes.push([byte(from), byte(to), insert.toString()]);
        }, true);
        after += raw.slice(last);
        assert.equal(state.toText(after).toString(), tx.newDoc.toString(), id);
        console.log(JSON.stringify({...example, kind: 'search', matches, next, previous, changes, after}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
