// node crates/parity-tests/tests/fixtures/state_combine_config.mjs <archive-root>
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = realpathSync(mkdtempSync(join(tmpdir(), 'state-config-combine-')));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {combineConfig} = await load('@codemirror/state');
    for (const [name, inputs, defaults, rules] of [
        ['numeric keys before names', [[['z', 1], ['2', 2], ['1', 3], ['01', 4], ['4294967294', 5], ['4294967295', 6]], [['z', 2], ['2', 3], ['1', 4], ['01', 5], ['4294967295', 7], ['4294967294', 6]]], [], Object.fromEntries(['z', '2', '1', '01', '4294967294', '4294967295'].map(key => [key, 'numbers']))],
        ['last definition wins', [[['z', 1], ['a', 2], ['z', 3]]], [['z', 99], ['b', 2], ['b', 3]], {}],
        ['default only', [], [['size', 2], ['flag', true]], {}],
        ['undefined never overrides a defined value', [[['size', 2]], [['size'], ['flag']]], [['size', 3], ['flag', false]], {}],
        ['missing, undefined, and null differ', [[['flag'], ['mode', null]]], [['mode', 'fallback']], {}],
        ['equal inputs do not cause conflicts', [[['style', 'a']], [['style', 'a']]], [], {}],
        ['combine in input order', [[['x', 1], ['y', 1]], [['y', 2], ['x', 2]], [['x', 3], ['y', 3]]], [['x', 8]], {x: 'numbers', y: 'numbers'}],
        ['a rule can return undefined and allow defaults', [[['x', 1], ['y', 1]], [['x', 2], ['y', 2]], [['y', 3]]], [['x', 8]], {x: 'reset', y: 'reset'}],
        ['first conflict stops evaluation', [[['x', 1], ['b', 1], ['a', 1]], [['x', 3], ['b', 3], ['a', 3]]], [], {x: 'numbers'}],
    ]) {
        const calls = [];
        const merge = Object.fromEntries(Object.entries(rules).map(([key, rule]) => [key, (left, right) => {
            calls.push([key, left, right]);
            return rule === 'numbers' ? left * 10 + right : undefined;
        }]));
        let values = null, ordered = null, conflict = null;
        try {
            const entries = Object.entries(combineConfig(inputs.map(Object.fromEntries), Object.fromEntries(defaults), merge));
            ordered = entries.map(([key, value]) => value === undefined ? [key] : [key, value]);
            values = entries.sort(([a], [b]) => a.localeCompare(b)).map(([key, value]) => value === undefined ? [key] : [key, value]);
        } catch (error) {
            conflict = error.message.replace('Config merge conflict for field ', '');
        }
        console.log(JSON.stringify({name, inputs, defaults, rules, calls, values, ordered, conflict}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
