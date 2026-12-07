// node crates/state/tests/fixtures/utf16_combine_config.mjs <offline-archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'utf16-combine-config-'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const name = '@codemirror/state';
    const {version, integrity} = pins.get(name);
    const {combineConfig} = await load(name);
    console.log(JSON.stringify({pin: [name, version, integrity]}));
    const high = '\ud800', low = '\udc00', pair = '\ud800\udc00', replacement = '\ufffd';
    const units = key => key.split('').map(ch => ch.charCodeAt(0));
    const rows = entries => entries.map(([key, value]) => value === undefined ? [units(key)] : [units(key), value]);
    for (const [caseName, inputs, defaults, rules] of [
        ['numeric limits and insertion order', [[['b', 1], ['00', 2], ['4294967295', 3], ['4294967294', 4], ['0', 5], ['10', 6], ['2', 7], ['', 8], ['-0', 9]]], [['1', 10], ['019', 11], ['a', 12]], []],
        ['numeric callback order', [[['2', 2], ['1', 1], ['a', 3]], [['a', 4], ['2', 5], ['1', 6]]], [], [['2', 'sum'], ['1', 'sum'], ['a', 'reset']]],
        ['first numeric conflict', [[['a', 1], ['4294967293', 1], ['01', 1], ['12', 1], ['10', 1]], [['a', 2], ['01', 2], ['4294967293', 2], ['12', 2], ['10', 2]]], [], [['10', 'sum']]],
        ['duplicate definitions', [[['x', 4], ['0', 5], ['y', 6], ['x', 7]], [['y', 7], ['x', 8], ['y', 9], ['x'], ['x', 10]]], [['0', 99], ['z', 11], ['z', 12]], [['y', 'sum'], ['x', 'sum']]],
        ['undefined reset keeps position', [[['b', 1], ['01', 2], ['1', 3]], [['01', 3], ['b', 3]]], [['2', 4], ['01', 9], ['b', 8]], [['01', 'reset'], ['b', 'reset']]],
        ['non-ASCII digits are names', [[['２', 4], [low, 1], ['1', 2], [high, 3], ['١', 5], ['0', 6]]], [], []],
        ['distinct units', [[[high, 1], [low, 2], [replacement, 3]], [[pair, 4], [high, 1]]], [[low, 5], [high + 'x', 6]], []],
        ['ordered merge and undefined reset', [[[low, 1], [high, 2]], [[high, 3], [low, 3]], [[low], [pair, 7], [high, 4]]], [[low, 9]], [[high, 'sum'], [low, 'reset']]],
        ['first distinct conflict', [[[pair, 1], [high, 2], [low, 3]], [[pair, 4], [high, 4], [low, 4]]], [], [[pair, 'sum'], [low, 'sum']]],
        ['same sequence via scalar and escapes', [[[String.fromCodePoint(0x10000), 1]], [[pair, 4]]], [[high, 5], [high + low + high]], [[pair, 'sum']]],
    ]) {
        const calls = [];
        const combine = Object.fromEntries(rules.map(([key, rule]) => [key, (a, b) => {
            calls.push([units(key), a, b]);
            return rule === 'sum' ? a + b : undefined;
        }]));
        let result, ordered;
        try {
            const entries = Object.entries(combineConfig(inputs.map(Object.fromEntries),
                Object.fromEntries(defaults), combine));
            ordered = rows(entries);
            result = {entries: rows(entries.sort(([a], [b]) => a < b ? -1 : a > b ? 1 : 0))};
        } catch (e) {
            const prefix = 'Config merge conflict for field ';
            assert(e.message.startsWith(prefix));
            result = {conflict: units(e.message.slice(prefix.length))};
        }
        console.log(JSON.stringify({name: caseName, inputs: inputs.map(rows), defaults: rows(defaults),
            rules: rows(rules), calls, result, ordered}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
