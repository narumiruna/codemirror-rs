// node crates/parity-tests/tests/fixtures/search_utf16_announcements.mjs <archive-root> | diff - crates/parity-tests/tests/fixtures/search_utf16_announcements.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'search-utf16-announcements-'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2] ?? scratch), scratch);
    const {EditorSelection, EditorState, Text, Transaction} = await load('@codemirror/state');
    const {EditorView} = await load('@codemirror/view');
    const {findNext, findPrevious, replaceNext, replaceAll, selectMatches, selectSelectionMatches, search,
        SearchQuery, setSearchQuery} = await load('@codemirror/search');
    for (const [name, version] of [['search', '6.7.3'], ['state', '6.7.6'], ['view', '6.44.0']]) {
        assert.equal(pins.get(`@codemirror/${name}`).version, version);
    }

    const translations = [
        {'current match': 'Résultat $$ $1', 'replaced match on line $': 'Ligne $01 ($) $$ $2 $0'},
        {'current match': 'not used', 'on line': 'à la ligne', 'replaced $ matches': 'Total $$: $1'},
    ];
    const commands = {findNext, findPrevious, replaceNext, replaceAll, selectMatches, selectSelectionMatches};
    const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
    const wire = changes => changes.toJSON().map(part =>
        Array.isArray(part) ? [part[0], ...part.slice(1).map(units)] : part);
    const range = ({anchor, head, assoc}) => [anchor, head, assoc];
    const selection = sel => sel ? {main: sel.mainIndex, ranges: sel.ranges.map(range)} : null;
    const scrollEffect = EditorView.scrollIntoView(0).type;

    for (const example of [
        {action: 'findNext', name: 'read-only find with both context cuts inside surrogate pairs',
            lines: ['intro', '😀' + 'x'.repeat(29) + 'hit' + 'y'.repeat(29) + '😀'], readOnly: true,
            phrases: translations},
        {action: 'findNext', name: 'context trims at punctuation and ECMAScript whitespace but not NEL',
            lines: ['x'.repeat(11) + '\u0085left!  ' + 'l'.repeat(20) + 'hit' + 'r'.repeat(20) + '\uFEFF?!' + 'z'.repeat(12)]},
        {action: 'findNext', name: 'do not trim the last break exactly thirty units from the end',
            lines: ['hit!' + 'x'.repeat(31)]},
        {action: 'findNext', name: 'excerpt uses the configured separator only for stored breaks',
            lines: ['lead', 'a\r', 'B\n \ud800 tail'], query: 'a\r\nB', separator: '\ud800::\udc00',
            phrases: [{'current match': '', 'on line': '\udc00 #'}]},
        {action: 'findPrevious', name: 'reverse wrap to a match starting exactly on a stored break',
            lines: ['edge', 'second', 'tail'], query: '\n'},
        {action: 'findPrevious', name: 'excerpt reaches next line when the match ends at its start',
            lines: ['first', 'second'], before: [12, 12], query: 'first\n', separator: '\r\n'},
        {action: 'replaceNext', name: 'use starting line and excerpt when an edit moves the next selection',
            lines: ['intro', 'cat after', 'pre cat!'], query: 'cat', before: [9, 6],
            replacement: 'new::\ud800', separator: '::', phrases: translations},
        {action: 'replaceNext', name: 'select without replacing or announcing a replacement',
            lines: ['other', ' cat!'], query: 'cat', replacement: 'unused'},
        {action: 'replaceNext', name: 'replace the only match with no follow-up selection',
            lines: ['first', '  hit!'], before: [11, 8]},
        {action: 'replaceNext', name: 'skip an imprecise match and announce only the follow-up',
            lines: ['ﬃ', ' i'], query: 'i'},
        {action: 'replaceNext', name: 'imprecise hit with no successor dispatches without announcements',
            lines: ['ﬃ'], query: 'i'},
        {action: 'replaceAll', name: 'count adjacent precise edits before coalescing and skip imprecise hits',
            lines: ['ﬃfff'], query: 'f', replacement: 'f', phrases: [
                {'replaced $ matches': 'Total $$: $1'}, {'replaced $ matches': 'not used'},
            ]},
        {action: 'replaceAll', name: 'count only precise matches of a normalized query',
            lines: ['ﬃff'], query: 'f', replacement: ''},
        {action: 'selectMatches', name: 'bulk selection in read-only state does not announce',
            lines: ['hit hit'], readOnly: true},
        {action: 'selectSelectionMatches', name: 'selection-based bulk search does not announce',
            lines: ['hit hit'], before: [7, 4]},
        {action: 'findNext', name: 'no match means no dispatch', lines: ['miss']},
        {action: 'findPrevious', name: 'no match after wrapping means no dispatch', lines: ['miss'], before: [4, 4]},
        {action: 'replaceNext', name: 'no first hit means no dispatch', lines: ['miss']},
        {action: 'replaceAll', name: 'no precise match means no dispatch', lines: ['ﬃ'], query: 'i'},
        {action: 'replaceNext', name: 'read-only replacement cannot edit a selected match',
            lines: ['hit hit'], before: [0, 3], replacement: 'changed', readOnly: true},
        {action: 'replaceAll', name: 'read-only bulk replacement cannot edit matches',
            lines: ['hit hit'], replacement: 'changed', readOnly: true},
        {action: 'findNext', regexp: true, name: 'regex excerpt includes original units across a stored break',
            lines: ['pre\ud800 a', '😀 b'], query: 'a\\n😀', separator: '::', phrases: translations},
        {action: 'findPrevious', regexp: true, name: 'reverse regex wrap announces an empty match',
            lines: ['gap', ' tail!'], query: '(?=!)'},
        {action: 'replaceNext', regexp: true, name: 'regex announce and map a second capture after replacing',
            lines: ['a1', 'a2'], before: [0, 2], query: '(a)([1-2])', replacement: '$2$1::\ud800',
            separator: '::', phrases: translations},
        {action: 'replaceAll', regexp: true, name: 'count bounded regex matches even when all edits are empty',
            lines: ['a1', 'a2'], query: '(?=a)', phrases: translations},
        {action: 'selectMatches', regexp: true, name: 'regex bulk selection has no announcement',
            lines: ['one hit hit', 'hit'], query: 'h.t', readOnly: true},
        {action: 'findNext', regexp: true, name: 'missing regex match publishes no effect',
            lines: ['other'], query: '(a){1,2}'},
    ]) {
        const {action, name, lines, before = [0, 0], query = 'hit', replacement = '', separator = '',
            phrases = [], readOnly = false, regexp = false} = example;
        const doc = Text.of(lines);
        const extensions = [search(), EditorState.allowMultipleSelections.of(true), EditorState.readOnly.of(readOnly),
            ...phrases.map(map => EditorState.phrases.of(map))];
        if (separator) extensions.push(EditorState.lineSeparator.of(separator));
        const spec = new SearchQuery({search: query, replace: replacement, literal: true, caseSensitive: true, regexp});
        assert.ok(spec.valid, name);
        const state = EditorState.create({doc, extensions, selection: EditorSelection.single(...before)})
            .update({effects: setSearchQuery.of(spec)}).state;
        let tx;
        const handled = commands[action]({state, plugin() { return null; }, dispatch(spec) {
            assert.equal(tx, undefined, name);
            tx = spec instanceof Transaction ? spec : state.update(spec);
        }});
        assert.equal(handled, !!tx, name);
        let result = null;
        if (tx) {
            const scroll = tx.effects.filter(effect => effect.is(scrollEffect));
            assert.ok(scroll.length <= 1 && !tx.scrollIntoView, name);
            assert.ok(tx.effects.every(effect => effect.is(scrollEffect) || effect.is(EditorView.announce)), name);
            if (scroll.length) assert.equal(tx.effects.at(-1), scroll[0], name);
            result = {
                announce: tx.effects.filter(effect => effect.is(EditorView.announce)).map(effect => units(effect.value)),
                changes: wire(tx.changes), lines: tx.newDoc.toJSON().map(units),
                selected: selection(tx.selection), selection: selection(tx.newSelection),
                scroll: scroll.length ? range(scroll[0].value.range) : null, event: tx.annotation(Transaction.userEvent),
            };
        }
        console.log(JSON.stringify({action, regexp, name, lines: lines.map(units), before, query: units(query),
            replacement: units(replacement), separator: units(separator), phrases: phrases.map(map =>
                Object.fromEntries(Object.entries(map).map(([key, value]) => [key, units(value)]))), readOnly, result}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
