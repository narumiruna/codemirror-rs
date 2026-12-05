// node crates/parity-tests/tests/fixtures/completion_match_ranges_utf16.mjs <local pinned archives>
import assert from 'node:assert/strict';
import {appendFileSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {fileURLToPath} from 'node:url';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const work = mkdtempSync(join(tmpdir(), 'completion-match-ranges-pins-'));
const emit = row => console.log(JSON.stringify(row));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
const pairs = ranges => Array.from({length: ranges.length / 2}, (_, i) => ranges.slice(i * 2, i * 2 + 2));
try {
    const ac = '@codemirror/autocomplete';
    const pins = pinnedModules(process.argv[2], work, {offline: true});
    const pin = pins.pins.get(ac);
    assert.equal(pin.version, '6.20.4');
    appendFileSync(fileURLToPath(pins.install(ac).url), '\nexport {sortOptions, ActiveResult};\n');
    emit({package: `${ac}@${pin.version}`, integrity: pin.integrity});
    const {autocompletion, sortOptions, ActiveResult} = await pins.load(ac);
    const {EditorState, Text} = await pins.load('@codemirror/state');
    const cases = [
        {name: 'style-not-ranking', lines: ['a'], sources: [
            {range: [0, 1], filter: true, custom: true, options: [
                {label: 'apple'}, {label: 'alpha', displayLabel: ''},
                {label: 'ample', displayLabel: 'x😀', ranges: [2, 3], boost: 7},
                {label: 'another', displayLabel: 'A\ud800', ranges: [1, 2]},
                {label: 'nope', displayLabel: 'NO!', ranges: [0, 1]},
            ]},
            {range: [0, 1], filter: false, custom: true, options: [
                {label: 'z\udc00', ranges: [1, 2]}, {label: 'z\udc00', ranges: [0, 1]},
                {label: 'zebra', displayLabel: '\ud800\udc00z', ranges: [1, 2, 2, 3]},
            ]},
            {range: [0, 1], filter: true, custom: false, options: [
                {label: 'animal', displayLabel: '🐈'}, {label: 'axis'},
            ]},
            {range: [0, 1], filter: false, custom: false, options: [{label: 'anonymous'}]},
        ]},
        {name: 'surrogate-interior', lines: ['😀'], sources: [
            {range: [0, 1], filter: true, custom: true, options: [
                {label: '😀foo', displayLabel: '\udc00foo', ranges: [0, 1]},
                {label: '😃bar', displayLabel: 'A😀', ranges: [1, 2]},
                {label: '\udc00abc', displayLabel: 'X', ranges: [0, 1]},
            ]},
        ]},
        {name: 'empty-match', lines: [''], sources: [
            {range: [0, 0], filter: true, custom: true, options: [
                {label: 'foo', displayLabel: 'x😀', ranges: [1, 2]},
                {label: 'bar', displayLabel: 'y', ranges: []},
            ]},
        ]},
        {name: 'stored-separator', lines: ['a\r', 'b'], separator: '\ud800|', sources: [
            {range: [0, 4], filter: true, custom: true, options: [
                {label: 'a\r\ud800|b end', displayLabel: 'α😀', ranges: [1, 2]},
                {label: 'a\r\nb end', displayLabel: 'α', ranges: []},
            ]},
        ]},
    ];
    for (const {name, lines, sources, separator} of cases) {
        const calls = [];
        const state = EditorState.create({doc: Text.of(lines), extensions: [
            ...(separator === undefined ? [] : [EditorState.lineSeparator.of(separator)]),
            autocompletion({filterStrict: true, compareCompletions: () => 0}),
        ]});
        const sets = sources.map(({range: [from, to], filter, options, custom}, source) => {
            const result = {from, to, filter, options};
            if (custom) result.getMatch = (option, found) => {
                const index = options.indexOf(option);
                assert.notEqual(index, -1);
                calls.push([source, index, found === undefined ? null : pairs(found)]);
                assert.ok(option.ranges);
                return option.ranges;
            };
            return new ActiveResult(() => result, true, from, result, from, to);
        });
        const pack = rows => rows.map(row => {
            const source = sets.findIndex(set => set.source === row.source);
            const index = sources[source].options.indexOf(row.completion);
            assert.notEqual(index, -1);
            return [source, index, row.score, pairs(row.match)];
        });
        const custom = pack(sortOptions(sets, state));
        for (const {result} of sets) delete result.getMatch;
        const stock = pack(sortOptions(sets, state));
        assert.deepEqual(custom.map(row => row.slice(0, 3)), stock.map(row => row.slice(0, 3)));
        emit({name, lines: lines.map(units), separator: separator === undefined ? null : units(separator),
            sources: sources.map(source => ({...source, options: source.options.map(option => ({...option,
                label: units(option.label), displayLabel: option.displayLabel === undefined ? null : units(option.displayLabel),
                ranges: pairs(option.ranges ?? []),
            }))})), calls, custom, stock});
    }
} finally {
    rmSync(work, {recursive: true, force: true});
}
