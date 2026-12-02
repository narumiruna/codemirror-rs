// node crates/parity-tests/tests/fixtures/search_utf16_selection.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'search-unit-selection.'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2] ?? root), root);
    assert.equal(pins.get('@codemirror/search').version, '6.7.3');
    const {EditorState, EditorSelection, Text, Transaction} = await load('@codemirror/state');
    const {EditorView, ViewPlugin} = await load('@codemirror/view');
    const {selectNextOccurrence, highlightSelectionMatches} = await load('@codemirror/search');
    const units = text => Array.from({length: text.length}, (_, at) => text.charCodeAt(at));
    const selection = ({ranges, main = 0}) => EditorSelection.create(ranges.map(([anchor, head]) => EditorSelection.range(anchor, head)), main);
    const raw = sel => ({ranges: sel.ranges.map(({anchor, head, assoc, goalColumn, bidiLevel}) => [anchor, head, assoc, goalColumn ?? null, bidiLevel]),
        main: sel.mainIndex});
    const scrollIntoView = EditorView.scrollIntoView(0).type;
    const open = (test, extensions = []) => EditorState.create({doc: Text.of(test.lines), selection: selection(test), extensions: [
        EditorState.allowMultipleSelections.of(!test.single), EditorState.readOnly.of(!!test.readOnly),
        test.separator ? EditorState.lineSeparator.of(test.separator) : [],
        test.rule ? EditorState.languageData.of((state, pos) => pos < test.rule[0] ? [{wordChars: test.rule[1]}] : []) : [],
        ...extensions,
    ]});
    const entry = ({lines, separator, rule, ...fields}) => ({...fields, lines: lines.map(units), separator: units(separator ?? ''),
        rule: rule ? [rule[0], units(rule[1])] : null});
    for (const test of [
        {name: 'expand all heads when any selection is empty', lines: ['go-fast go', 'rest now'], ranges: [[3, 3], [13, 11]], main: 1, rule: [8, '-']},
        {name: 'no word at a lone surrogate', lines: ['!\ud800!'], ranges: [[1, 1]]},
        {name: 'word range starts from a split astral letter', lines: ['𐐀end rest'], ranges: [[1, 1]]},
        {name: 'whole word skips partial occurrence', lines: ['cat catch cat'], ranges: [[3, 0]], readOnly: true},
        {name: 'main range stays backward through wrap and skips existing starts', lines: ['cat cat', 'cat cat'], ranges: [[0, 3], [15, 12]], main: 1},
        {name: 'different selected strings do not expand', lines: ['cat dog cat'], ranges: [[0, 3], [4, 7]]},
        {name: 'wrap cut truncates a valid touching occurrence', lines: ['catcat'], ranges: [[3, 6]]},
        {name: 'logical line separator determines query units', lines: ['ax', 'y--x|y'], ranges: [[1, 4]], separator: '|'},
        {name: 'same bounds in distinct lines may use different word rules', lines: ['a-b ab a-b'], ranges: [[0, 3]], rule: [4, '-']},
        {name: 'case-sensitive NFKD accepts an imprecise hit', lines: ['f ﬃ'], ranges: [[0, 1]], rule: [0, '']},
        {name: 'a partial substring may enter the normalized ligature', lines: ['ff ﬃ'], ranges: [[0, 1]]},
        {name: 'single selection policy still reveals another occurrence', lines: ['a a'], ranges: [[0, 1]], single: true},
        {name: 'a clipped unit endpoint is not rounded to a native scalar', lines: ['x😀 x😀'], ranges: [[1, 2]]},
    ]) {
        const state = open(test);
        let result = null;
        const handled = selectNextOccurrence({state, dispatch(tr) {
            assert.equal(result, null);
            assert.ok(tr instanceof Transaction);
            const reveal = tr.effects.find(effect => effect.is(scrollIntoView));
            result = {planned: raw(tr.newSelection), selection: raw(tr.state.selection), scroll: reveal ? [reveal.value.range.from, reveal.value.y] : null,
                user: tr.annotation(Transaction.userEvent) ?? null, scrollIntoView: tr.scrollIntoView};
        }});
        assert.equal(handled, !!result);
        console.log(JSON.stringify({kind: 'occurrence', ...entry(test), result}));
    }
    for (const test of [
        {name: 'word around a caret marks the current word and disjoint words', lines: ['word sword word', 'word'], ranges: [[1, 1]],
            visible: [[0, 15], [16, 20]], options: {highlightWordAroundCursor: true}},
        {name: 'entire set suppressed when cap is exceeded', lines: ['x x x'], ranges: [[0, 0]], visible: [[0, 5]],
            options: {highlightWordAroundCursor: true, maxMatches: 2}},
        {name: 'selection minimum counts units, not scalars', lines: ['😀 😀'], ranges: [[0, 2]], visible: [[0, 5]], options: {minSelectionLength: 2}},
        {name: 'do not mark with two selections', lines: ['a a a'], ranges: [[0, 1], [2, 3]], visible: [[0, 5]], options: {}},
        {name: 'whole words reject selected punctuation at an edge', lines: ['a! a!'], ranges: [[0, 2]], visible: [[0, 5]], options: {wholeWords: true}},
        {name: 'logical separator can act as a word character', lines: ['y', 'y y'], ranges: [[2, 3]], visible: [[0, 5]], options: {wholeWords: true}, separator: 'x'},
        {name: 'partial match cannot cross visible boundary', lines: ['a𐐀 a𐐀'], ranges: [[0, 3]], visible: [[4, 6]], options: {}},
        {name: 'configured separator participates only in selected text', lines: ['ax', 'y--x|y'], ranges: [[1, 4]], visible: [[0, 9]], options: {}, separator: '|'},
        {name: 'selection max counts stored break once', lines: ['x'.repeat(199), 'x'.repeat(199), ''], ranges: [[0, 200]],
            visible: [[0, 400]], options: {}},
        {name: 'a longer selection produces no highlights', lines: ['a'.repeat(201), 'a'.repeat(201)], ranges: [[0, 201]],
            visible: [[0, 403]], options: {}},
        {name: 'configured cursor flags combine by OR', lines: ['x x x'], ranges: [[0, 0]], visible: [[0, 5]],
            configs: [{highlightWordAroundCursor: false, maxMatches: 4}, {highlightWordAroundCursor: true, maxMatches: 3}]},
        {name: 'configured lengths and caps use minima', lines: ['ab ab ab'], ranges: [[0, 2]], visible: [[0, 8]],
            configs: [{minSelectionLength: 4, maxMatches: 100}, {minSelectionLength: 2, maxMatches: 2}]},
        {name: 'one capped configuration suppresses every mark', lines: ['ab ab ab'], ranges: [[0, 2]], visible: [[0, 8]],
            configs: [{minSelectionLength: 4, maxMatches: 100}, {minSelectionLength: 2, maxMatches: 1}]},
    ]) {
        const ext = test.configs ? test.configs.flatMap(config => highlightSelectionMatches(config)) : highlightSelectionMatches(test.options);
        const plugin = ext.find(value => value instanceof ViewPlugin);
        assert.ok(plugin);
        const state = open(test, ext);
        for (const [from, to] of test.visible) assert.ok(from <= to && to <= state.doc.length, test.name);
        const found = plugin.create({state, visibleRanges: test.visible.map(([from, to]) => ({from, to}))}).decorations;
        const marks = [];
        for (let mark = found.iter(); mark.value; mark.next()) {
            marks.push({range: [mark.from, mark.to], main: mark.value.spec.class.includes('-main')});
        }
        console.log(JSON.stringify({kind: 'marks', ...entry(test), marks}));
    }
    const conflict = {name: 'conflicting whole-word options', lines: ['word'], ranges: [[0, 0]], configs: [{wholeWords: true}, {wholeWords: false}]};
    assert.throws(() => open(conflict, conflict.configs.flatMap(config => highlightSelectionMatches(config))), /Config merge conflict/);
    console.log(JSON.stringify({kind: 'conflict', ...entry(conflict)}));
} finally {
    rmSync(root, {recursive: true, force: true});
}
