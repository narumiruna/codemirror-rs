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
        let result;
        try {
            result = {entries: rows(Object.entries(combineConfig(inputs.map(Object.fromEntries),
                Object.fromEntries(defaults), combine)).sort(([a], [b]) => a < b ? -1 : a > b ? 1 : 0))};
        } catch (e) {
            const prefix = 'Config merge conflict for field ';
            assert(e.message.startsWith(prefix));
            result = {conflict: units(e.message.slice(prefix.length))};
        }
        console.log(JSON.stringify({name: caseName, inputs: inputs.map(rows), defaults: rows(defaults),
            rules: rows(rules), calls, result}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
