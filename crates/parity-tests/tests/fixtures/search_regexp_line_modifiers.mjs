// From the repository root (Node 26, with the archive directory laid out as in pinned_modules.mjs):
// node crates/parity-tests/tests/fixtures/search_regexp_line_modifiers.mjs <archive-root> | diff - crates/parity-tests/tests/fixtures/search_regexp_line_modifiers.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'search-line-modifiers-'));
try {
    const modules = pinnedModules(resolve(process.argv[2]), scratch);
    const {RegExpCursor, SearchQuery, replaceAll, search, setSearchQuery} = await modules.load('@codemirror/search');
    const {EditorState, Text, Transaction} = await modules.load('@codemirror/state');
    const {EditorView} = await modules.load('@codemirror/view');
    const pin = modules.pins.get('@codemirror/search');
    assert.equal(pin.version, '6.7.3');
    console.log(JSON.stringify({kind: 'pin', name: pin.name, version: pin.version, integrity: pin.integrity}));

    // Fixed, small, non-backtracking examples. No patterns or text from arguments.
    const cases = [
        {id: 'dotAll alone keeps the line cursor', doc: '🦀 a\nb a\u2028b a\rb a\u2029b aXb', pattern: 'a(?s:(.))b'},
        {id: 'dotAll in a multiline cursor with a filter', doc: '🦀 A\nb | a\u2028b | a\u2029B | a.b | a\rb',
            pattern: 'a(?s:(.))b|\\sQ', ignoreCase: true, rejectText: 'a\u2028b'},
        {id: 'dotAll restored after nested groups and before siblings', doc: 'A\u2028(x)\u2029Z A\u2028(\u2029)\u2029Z q.\u2028r q.😀r',
            pattern: 'A(?s-:(.)(?-s:[(](.)[)])(.))Z|q\\.(.)r'},
        {id: 'scoped anchors with a nested override', doc: '🦀\rB C\rD\nB C\rD',
            pattern: '(?-m:(^🦀)|(^B)|(?m:(^B))|(C$))|(D$)'},
        {id: 'both modifiers in one group', doc: '🦀A\nB\nC',
            pattern: '(?s-m:^(...)(B)$)|(?ms:^(C)$)|(?m-s:^(B)$)|\\sQ'},
        {id: 'disabled multiline anchors see the clipped chunk', doc: 'pre 🦀A\nB\nC',
            pattern: '(?sm:(?-m:^(...)(B)$))|\\sQ', from: 4, to: 9},
        {id: 'local case folding includes the Kelvin sign and long s', doc: 'Ks ks Kſ kS xx', pattern: '(?i:(ks))'},
        {id: 'disable global case folding and restore it for siblings', doc: 'Ab AΒ AB aB ſs SS Ss', ignoreCase: true,
            pattern: '(?-i:A)(b)|(?-i:ſ)(s)|S(?-i:s)'},
        {id: 'case and line flags nest independently', doc: 'é\u2028A É\u2028a É\u2029A', pattern: '(?is:(é(.)((?-i:A))))'},
        {id: 'uniform case flag keeps Unicode word boundaries', doc: 'xK K ſK K!', ignoreCase: true, pattern: '(?i:\\b(k)\\b)'},
        {id: 'unbounded case fold remains on the linear matcher', doc: 'A'.repeat(40) + 'a!', pattern: '(?i:(a+))!'},
        {id: 'case scope and bounded lookahead', doc: 'A! a! A? aA aZ! aK!', pattern: '(?i:(a)(?=[!k]))'},
        {id: 'raw Unicode line separators in a bounded lookbehind', doc: '😀X\u2028A B\u2029A C\nA Z\rA a',
            pattern: '(?m:(?<=^)(A))|(?-m:^(X))'},
        {id: 'dotAll and bounded lookahead preserve separator captures', doc: 'A\nB A\u2028B A\u2029C A.B',
            pattern: '(?s:(A.{1})(?=B))|\\sQ'},
        {id: 'backreference uses the case scope at its own position', doc: 'KK kK kk KK Kk',
            pattern: '(?i:(k))(?-i:\\1)'},
        {id: 'case-sensitive and folded word boundaries in separate scopes', doc: 'KK K! KK K! (K) (K) (ſ)',
            pattern: '(?-i:(?<exact>\\bK\\b))|(?i:(?<folded>\\b[kS]\\b))', ignoreCase: true},
        {id: 'word boundary in a locally folded scope', doc: 'éK KK K K ſx ſ k',
            pattern: '(?i:\\b([ks])\\b)|(?-i:\\b(K)\\b)'},

    ];
    for (const {id, doc, pattern, ignoreCase = false, rejectText, from = 0, to = doc.length} of cases) {
        const byteAt = pos => Buffer.byteLength(doc.slice(0, pos));
        const visits = [];
        const cursor = new RegExpCursor(Text.of(doc.split('\n')), pattern, {ignoreCase, test(from, to, match) {
            visits.push([byteAt(from), byteAt(to)]);
            return match[0] !== rejectText;
        }}, from, to);
        const matches = Array.from(cursor, hit => {
            assert.ok(hit.precise);
            return [byteAt(hit.from), byteAt(hit.to), ...hit.match];
        });
        console.log(JSON.stringify({kind: 'cursor', id, doc, pattern, ignoreCase, rejectText,
            range: [byteAt(from), byteAt(to)], visits, matches}));
    }

    const patterns = ['(?s-s:x)', '(?mm:x)', '(?-:x)', '(?m--s:x)', '(?s)', '(?s:x', '(?R:x)', '(?ii:x)', '(?i-i:x)'];
    for (const pattern of patterns) assert.equal(new SearchQuery({search: pattern, regexp: true}).valid, false);
    console.log(JSON.stringify({kind: 'invalid', patterns}));
    const boundedOut = ['(?i:(?=a+))', '(?i:\\b[a-z]+\\b)(?-i:A)', '(?s:(?=.{1,17}))', '(?i:(?=\\p{Letter}{16}\\P{Letter}{16}))'];
    for (const pattern of boundedOut) assert.ok(new SearchQuery({search: pattern, regexp: true}).valid);
    console.log(JSON.stringify({kind: 'nativeBound', patterns: boundedOut}));

    for (const [doc, pattern, replacement] of [
        ['😀a\nb | a\u2028b | aXb', 'a(?s:(.))b|\\sQ', '[$1]{$&}'],
        ['😀KK kK kk KK Kk', '(?i:(k))(?-i:\\1)', '$1[$&]'],
    ]) {
        const query = new SearchQuery({search: pattern, regexp: true, replace: replacement});
        assert.ok(query.valid);
        const state = EditorState.create({doc, extensions: search()}).update({effects: setSearchQuery.of(query)}).state;
        let tx;
        assert.ok(replaceAll({state, dispatch(spec) { tx = state.update(spec); }}));
        const byteAt = pos => Buffer.byteLength(doc.slice(0, pos));
        const changes = [];
        tx.changes.iterChanges((from, to, _newFrom, _newTo, insert) => changes.push([byteAt(from), byteAt(to), insert.toString()]));
        const announce = tx.effects.filter(effect => effect.is(EditorView.announce)).map(effect => effect.value);
        console.log(JSON.stringify({kind: 'replaceAll', doc, pattern, replacement, changes, announce,
            event: tx.annotation(Transaction.userEvent), after: tx.newDoc.toString()}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
