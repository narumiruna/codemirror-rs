// node crates/state/tests/fixtures/numeric_helpers.mjs target/cm-reference/archives
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {runInNewContext} from 'node:vm';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'numeric-helpers-'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    const name = '@codemirror/state';
    const {fromCodePoint, codePointAt, codePointSize, findClusterBreak, countColumn, findColumn} = await load(name);
    assert.equal(pins.get(name).version, '6.7.6');
    const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
    const label = n => Object.is(n, -0) ? '-0' : String(n);
    for (const n of [-Infinity, -4294967297, -65537, -1.99, -.5, -0, 0, 65.9, 0xd800, 0xdfff,
        65535, 65535.5, 65536, 65536.99, 0x10ffff, 0x110000, 0x80010000, 0xffffffff,
        2 ** 32, 2 ** 32 + 65536, 2 ** 53, Number.MAX_VALUE, Infinity, NaN]) {
        console.log(JSON.stringify({n: label(n), units: units(fromCodePoint(n)), size: codePointSize(n)}));
    }
    for (const pos of [Infinity, Number.MAX_VALUE, -Infinity, -Number.MAX_VALUE]) {
        for (const dir of [false, true]) for (const ext of [false, true]) {
            // The pin can repeat a probe at the same binary64 position. Keep
            // the oracle bounded, and distinguish timeout from any JS error.
            let result;
            if (pos > 0 ? !dir : dir && ext) {
                assert.throws(() => runInNewContext('findClusterBreak("a", pos, dir, ext)',
                    {findClusterBreak, pos, dir, ext}, {timeout: 200}), {code: 'ERR_SCRIPT_EXECUTION_TIMEOUT'});
                result = 'stalled';
            } else { result = label(findClusterBreak('a', pos, dir, ext)); }
            console.log(JSON.stringify({extreme: label(pos), dir, ext, result, at: label(codePointAt('a', pos))}));
        }
    }
    for (const text of ['', '😀A\ud800', '\udc00', '🇫🇮🇹🇼\u0300\u200dz', '\t\u0301x\t']) {
        for (const p of [-4096.5, -3, -1, -.75, -0, 0, .75, 1, 1.75, 2, 2.5, text.length, text.length + 1.5, 100.75, NaN]) {
            console.log(JSON.stringify({text: units(text), p: label(p), at: label(codePointAt(text, p)),
                breaks: [false, true].flatMap(dir => [false, true].map(ext => label(findClusterBreak(text, p, dir, ext))))}));
        }
        for (const tab of [-Infinity, -3.5, -0, .5, 2.5, Infinity, NaN]) {
            for (const n of [-Infinity, -.5, -0, 1.5, text.length, Infinity, NaN]) {
                console.log(JSON.stringify({text: units(text), tab: label(tab), n: label(n), count: label(countColumn(text, tab, n)),
                    find: [false, true].map(strict => findColumn(text, n, tab, strict))}));
            }
        }
    }
} finally { rmSync(root, {recursive: true, force: true}); }
