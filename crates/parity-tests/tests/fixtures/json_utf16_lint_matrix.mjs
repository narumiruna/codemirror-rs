// node crates/parity-tests/tests/fixtures/json_utf16_lint_matrix.mjs <offline-archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'json-lint-matrix-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {Text} = await load('@codemirror/state');
    const {jsonParseLinter} = await load('@codemirror/lang-json');
    const lint = jsonParseLinter(), units = s => s.split('').map(c => c.charCodeAt(0));
    const contexts = [['', ''], ['[', ']'], ['{"k":', '}'], ['{"x":1,', '}'], ['["你😀",', ']'],
        ['{', '}'], ['[0', ']'], ['{"k"', '}'], ['["😀', ']'], ['{"x":"abc\\', '"}'], ['{/*', '*/}'],
        ['{', ''], ['{\r\n', '}'], [' '.repeat(40), ' '.repeat(40)], [' '.repeat(8), ' '.repeat(30)],
        [' '.repeat(10), ' '.repeat(30)], [' '.repeat(30), ' '.repeat(8)]];
    const tokens = ['', '?', ']', '[', '}', '{', '\\', '"', '"\\', '"\\u', '"\\uAB', '"\\u12]',
        '"\\U3"', 'null', 'false', 'true', '∞', 'undefined', 'NaN', 'Infinity', '[object Object]',
        '0', '1e', '1e+', '2e-.', '-', '+', '00', '-020.4', '01', '"x"', '\ud800', '\udc00', '😀', 'é',
        '\u0000', '\u001f', '\n', '\r', '\r\n', '\t', '\v', '\f', '\u00a0', '\u2028', '\u2029', '<😀>'];
    const alphabet = ['a', '1', 'f', '-', '"', '\\', '9', 'e', '+', '.', ':', ',', '}', '[', ']', '0',
        '{', '\r', '\n', '\t', '\0', '😀', 'é', '\udfff'];
    const prefixes = ['', '"', '[', '"\\', '"\\u', '{"k":', '-', '1.', '0', 'f', 'fal', 'true', 'n', 'nu',
        'nu\r', ' '.repeat(9), ' '.repeat(10), ' '.repeat(11)];
    const groups = [...contexts.map(([p, s]) => tokens.flatMap(t => [p + t + s, p + t, p + '\r\n' + t + s, p + '\r' + t + '\n' + s])),
        ...prefixes.map(p => alphabet.flatMap(a => alphabet.map(b => p + a + b)))];
    function observe(s) {
        const [d] = lint({state: {doc: Text.of([s])}});
        return d ? [d.from, units(d.message)] : null;
    }
    const results = groups.map(cases => {
        let hash = 0xcbf29ce484222325n;
        for (const s of cases) {
            for (const byte of Buffer.from(JSON.stringify([units(s), observe(s)]) + '\n')) {
                hash = BigInt.asUintN(64, (hash ^ BigInt(byte)) * 0x100000001b3n);
            }
        }
        return [cases.length, hash.toString(16).padStart(16, '0')];
    });
    console.log(JSON.stringify({contexts: contexts.map(c => c.map(units)), tokens: tokens.map(units),
        prefixes: prefixes.map(units), alphabet: alphabet.map(units), results}));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
