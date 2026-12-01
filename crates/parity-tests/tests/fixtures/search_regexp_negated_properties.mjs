// Run from the repository root with Node 26 and curl blocked on PATH:
// node crates/parity-tests/tests/fixtures/search_regexp_negated_properties.mjs <archive-root> | diff - crates/parity-tests/tests/fixtures/search_regexp_negated_properties.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'search-regexp-negated-properties-'));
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

    for (const [id, doc, pattern, sensitive = false] of [
        ['negative lowercase includes both cases', 'aA ẞß KKk ſSs 𐐀𐐨 😀', '(\\P{Lowercase_Letter}+)'],
        ['ASCII complement folds Kelvin and long s', 'aKKk ſSs Z 🦀z', '(\\P{ASCII}+)'],
        ['negative containing class excludes the whole folded property complement', 'AKKsZſz!5😀', '([^\\P{ASCII}]+)'],
        ['union with a literal inside a class', 'aKkXZſs5🦀', '([X\\P{ASCII}]+)'],
        ['ASCII complement with local case sensitivity', 'KKk ſSs éÉ', '((?-i:\\P{ASCII}+))'],
        ['ASCII complement with local case insensitivity', 'KKk ſSs éÉ', '((?i:\\P{ASCII}+))', true],
        ['nested scope restores case folding', 'kKk Kkk KKk ſSſ', '(\\P{ASCII})(?-i:(\\P{ASCII}))(\\P{ASCII})'],
        ['case-sensitive negative lowercase control', 'Aaẞß𐐀𐐨', '(\\P{Ll}+)', true],
        ['non-ASCII script complement', 'aµμΜ λΛ βΒ', '(\\P{Script=Greek}+)'],
        ['uncased property stays unchanged', 'A𐐨_4٣é🌈', '(\\P{Decimal_Number}+)'],
        ['empty property complement is still possible in an alternative', 'x X😀y', '(\\P{Any}+)|(x)'],
        ['outer negation can exclude all input', 'a AK𐐀🦀5', '([^\\P{Lt}\\P{Ll}]+)'],
    ]) {
        const options = {search: pattern, replace: '[$1/$2:$&]', regexp: true, caseSensitive: sensitive};
        const query = new SearchQuery(options);
        assert.ok(query.valid, id);
        const state = EditorState.create({doc, extensions: [search()]})
            .update({effects: setSearchQuery.of(query)}).state;
        const byte = at => Buffer.byteLength(doc.slice(0, at));
        const hit = found => found ? [byte(found.from), byte(found.to), ...found.match] : null;
        const matches = [...query.getCursor(state)].map(hit);
        assert.deepEqual([...new RegExpCursor(state.doc, pattern, {ignoreCase: !sensitive})].map(hit), matches, id);
        const next = hit(query.create().nextMatch(state, state.doc.length, state.doc.length));
        const previous = hit(query.create().prevMatch(state, 0, 0));
        let tx;
        const replaced = replaceAll({state, dispatch(spec) { tx = state.update(spec); }});
        assert.equal(replaced, matches.length > 0, id);
        const announce = tx?.effects.filter(effect => effect.is(EditorView.announce)).map(effect => effect.value) ?? [];
        console.log(JSON.stringify({kind: 'match', id, doc, pattern, sensitive, matches, next, previous,
            replace: options.replace, after: tx?.newDoc.toString() ?? doc, announce, event: tx?.annotation(Transaction.userEvent) ?? null}));
    }

    for (const [id, pattern] of [
        ['loose property alias remains invalid', '\\P{lowercase_letter}'],
        ['property cannot end a class range', '[A-\\P{ASCII}]'],
        ['property cannot start a class range', '[\\P{ASCII}-z]'],
    ]) {
        assert.equal(new SearchQuery({search: pattern, regexp: true}).valid, false, id);
        assert.throws(() => new RegExpCursor(EditorState.create({doc: 'a'}).doc, pattern, {ignoreCase: true}), SyntaxError, id);
        console.log(JSON.stringify({kind: 'invalid', id, pattern}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
