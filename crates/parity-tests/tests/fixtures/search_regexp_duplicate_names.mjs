// Run from the repository root with Node 26 and curl blocked on PATH:
// node crates/parity-tests/tests/fixtures/search_regexp_duplicate_names.mjs <archive-root> | diff - crates/parity-tests/tests/fixtures/search_regexp_duplicate_names.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'search-regexp-duplicate-names-'));
try {
    const modules = pinnedModules(resolve(process.argv[2]), scratch);
    const {RegExpCursor, SearchQuery, replaceAll, search, setSearchQuery} = await modules.load('@codemirror/search');
    const {EditorState, Transaction} = await modules.load('@codemirror/state');
    const {EditorView} = await modules.load('@codemirror/view');
    for (const [name, version] of [['@codemirror/search', '6.7.3'], ['@codemirror/state', '6.7.6'], ['@codemirror/view', '6.44.0']]) {
        const pin = modules.pins.get(name);
        assert.equal(pin.version, version);
        console.log(JSON.stringify({kind: 'pin', name, version, integrity: pin.integrity}));
    }

    for (const [id, doc, pattern] of [
        ['root alternatives', '🦀é! beta\né? beta', '(?<word>é[!?])|(?<word>b[a-z]+)'],
        ['nested alternatives share a suffix', '🦀a! b! c!', '(?:(?<n>a)|(?:(?<n>b)|(?<n>c)))!'],
        ['multiple names follow branch nesting', 'a,b c,d e,f', '(?<left>a),(?<right>b)|(?<right>c),(?:(?<left>d)|(?<left>e))|(?<left>e),(?<right>f)'],
        ['escaped name uses same identity', 'é 🦀 z', '(?<é>é)|(?<\\u00E9>🦀)|(?<é>z)'],
        ['pipes in a class and escapes are not alternatives', 'a|b a(b a)b a|c', '(?:(?<x>a)[|()]b|(?<x>a)\\|c)'],
        ['alternative inside a capture and flag scope', '🦀AB! ac! ab! AC!', '(?<outer>(?i:(?<n>ab)|(?<n>ac)))!'],
        ['counted alternation clears inactive slots', '🦀ab ba aa bb', '(?:(?<letter>a)|(?<letter>b)){2}'],
        ['bounded numbered reference uses its own slot', '🦀aa bb ab ba', '(?:(?<letter>a)|(?<letter>b))\\2'],
        ['named reference consumes the active slot', '🍎éé 🦀🦀 é! 🦀!', '(?:(?<n>é)|(?<n>🦀))\\k<n>'],
        ['an unset duplicate cannot bypass a mismatched active slot', '🍎é=é! 🦀=🦀! é=! 🦀=! 🦀=é!',
            '(?:(?<n>é)|(?<n>🦀))=\\k<n>!'],
        ['all slots can be unset and escaped names share one reference', '🍎β=β! 🦀=🦀! z=! β=!',
            '(?:(?<é>β)|(?<\\u00E9>🦀)|z)=\\k<\\u{E9}>!'],
        ['a quantifier applies to the entire named reference', '🍎aa aaa bbb bb',
            '(?:(?<n>a)|(?<n>b))\\k<n>{2}'],
        ['a repeated disjunction uses the final iteration', '🍎ab=b! ba=a! ab=a! ba=b! ab=! ba=!',
            '(?:(?<n>a)|(?<n>b)){2}=\\k<n>!'],
        ['a forward named reference sees both slots unset', '🍎=é! =🦀! é=é!',
            '\\k<n>=(?:(?<n>é)|(?<n>🦀))!'],
        ['the reference uses the local case scope', '🍎é=É! β=Β! É=é! β=é!',
            '(?:(?<n>é)|(?<n>β))=(?i:\\k<n>)!'],
        ['unquantified enclosing name is independent', 'aa bc', '(?<all>(?<n>a)a|(?<n>b)c)'],
    ]) {
        const options = {search: pattern, replace: '[$1/$2/$3:$&]', regexp: true, caseSensitive: true};
        const query = new SearchQuery(options);
        assert.ok(query.valid, id);
        const state = EditorState.create({doc, extensions: [search()]})
            .update({effects: setSearchQuery.of(query)}).state;
        const byte = at => Buffer.byteLength(doc.slice(0, at));
        const hit = ({from, to, match}) => [byte(from), byte(to), ...match];
        const matches = [...query.getCursor(state)].map(hit);
        assert.ok(matches.length > 0, id);
        assert.deepEqual([...new RegExpCursor(state.doc, pattern)].map(hit), matches, id);
        const next = hit(query.create().nextMatch(state, state.doc.length, state.doc.length));
        const previous = hit(query.create().prevMatch(state, 0, 0));
        let tx;
        assert.ok(replaceAll({state, dispatch(spec) { tx = state.update(spec); }}), id);
        const announce = tx.effects.filter(effect => effect.is(EditorView.announce)).map(effect => effect.value);
        console.log(JSON.stringify({kind: 'match', id, doc, pattern, matches, next, previous, replace: options.replace,
            after: tx.newDoc.toString(), announce, event: tx.annotation(Transaction.userEvent)}));
    }

    for (const [id, pattern] of [
        ['same branch', '(?<n>a)(?<n>b)|c'],
        ['overlapping branch sets', '(?:(?<n>a)|b)(?:c|(?<n>d))'],
        ['backreference does not make overlapping branches disjoint', '(?:(?<n>a)|b)(?:c|(?<n>d))\\k<n>'],
        ['parent and nested names', '(?<n>(?<n>a)|b)'],
        ['alternative followed by duplicate', '(?:(?<n>a)|(?<n>b))(?<n>c)'],
        ['optional groups can still appear together', '(?<n>a)?(?<n>b)?'],
        ['escaped spelling on same branch', '(?<é>a)(?<\\u00E9>b)'],
        ['class pipe does not separate duplicate names', '(?<n>a)[|](?<n>b)'],
        ['escaped pipe does not separate duplicate names', '(?<n>a)\\|(?<n>b)'],
    ]) {
        assert.equal(new SearchQuery({search: pattern, regexp: true}).valid, false, id);
        assert.throws(() => new RegExpCursor(EditorState.create({doc: 'a'}).doc, pattern), SyntaxError, id);
        console.log(JSON.stringify({kind: 'invalid', id, pattern}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
