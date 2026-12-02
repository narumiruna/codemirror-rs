// node crates/state/tests/fixtures/utf16_cluster.mjs <archive-root> > crates/state/tests/fixtures/utf16_cluster.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const archives = resolve(process.argv[2]);
const root = mkdtempSync(join(tmpdir(), 'codemirror-utf16-cluster.'));
try {
    const {load, pins} = pinnedModules(archives, root);
    const names = ['@codemirror/state', '@marijn/find-cluster-break'];
    const identity = names.map(name => {
        const {version, integrity} = pins.get(name);
        const archive = `${name.split('/').at(-1)}-${version}.tgz`;
        realpathSync(join(archives, name.replace('/', '__'), archive));
        return [name, version, integrity];
    });
    const {findClusterBreak} = await load(names[0]);
    const dependency = await load(names[1]);

    // Classify all code point values, including lone surrogate units, using
    // State's public API. A ZWJ joins in both modes and is not an extender.
    const extending = [];
    for (let code = 0; code <= 0x10ffff; code++) {
        const s = String.fromCodePoint(0x2e, code);
        const joins = findClusterBreak(s, 0, true, true) !== findClusterBreak(s, 0, true, false);
        assert.equal(joins, dependency.isExtendingChar(code), `U+${code.toString(16)}`);
        if (!joins) continue;
        const last = extending.at(-1);
        if (last?.[1] === code) last[1]++;
        else extending.push([code, code + 1]);
    }
    console.log(JSON.stringify({pins: identity, extending}));

    const [a, b, c, d, e] = Array.from({length: 5}, (_, i) => String.fromCodePoint(0x1f1e6 + i));
    const ri = a + b + c + d + e;
    const modes = [[false, true], [true, true], [false, false], [true, false]];
    for (const [name, text] of [
        ['empty', ''],
        ['ASCII and NUL', 'a\0b'],
        ['one surrogate pair', '\u{1f600}'],
        ['adjacent pairs with neighbors', 'x\u{1f600}\u{1f64a}y'],
        ['lone high', '\ud800'],
        ['lone low', '\udfff'],
        ['lone halves next to ASCII', '\ud800a\udc00b\udbff'],
        ['pair between lone halves', '\ud83d\ud83d\ude00\ude00'],
        ['combining marks', 'e\u0301\u0320o\u030b'],
        ['leading combining marks', '\u0301\u0300x'],
        ['marks attach to lone halves', 'x\ud800\u0301\udc00\u0300'],
        ['spacing mark and excluded Myanmar spacing mark', 'x\u093ex\u102b\u102d'],
        ['supplementary musical mark', 'x\u{1d165}y'],
        ['Unicode 17 additions next to non-extenders', 'x\u1ae0\u1aec\u{1e6e3}\u{1e6e4}y'],
        ['variation selector and emoji modifier', 'x\ufe0f\u{1f44d}\u{1f3ff}y'],
        ['supplementary selectors and tags above cutoff', 'x\u{e0100}\u{e0020}\u{e007f}y'],
        ['CRLF and control before a mark', 'x\r\n\u0301y'],
        ['Hangul Jamo', '\u1100\u1161\u11a8'],
        ['Indic consonant after a virama', '\u0915\u094d\u0937'],
        ['prepend character', '\u0600a'],
        ['joiners between ordinary characters', 'x\u200dy\u200dz'],
        ['leading and trailing joiners', '\u200dx\u200d\u200d'],
        ['mixed joiners, marks and a lone half', '\u0301\u200d\u0300x\u200d\ud800\u0301y'],
        ['joiner between emoji and ordinary text', 'x\u{1f600}\u200dy'],
        ['emoji family', '\u{1f469}\u200d\u{1f469}\u200d\u{1f467}\u200d\u{1f466}x'],
        ['one regional indicator', a],
        ['odd indicator run with neighbors', `x${ri}y`],
        ['even indicator run before another run', `${ri}${a}x${b}${c}`],
        ['different pair before indicators', `\u{1f600}${ri}`],
        ['lone halves next to an indicator run', `\ud83c${ri}\udde6`],
        ['joiner interrupts indicator parity', `${a}${b}\u200d${ri}x`],
        ['extender interrupts indicator parity', `${a}\u0300${ri}${b}`],
    ]) {
        const units = Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
        const breaks = Array.from({length: text.length + 1}, (_, at) => modes.map(([forward, includeExtending]) => {
            const result = findClusterBreak(text, at, forward, includeExtending);
            assert.equal(result, dependency.findClusterBreak(text, at, forward, includeExtending), name);
            return result;
        }));
        console.log(JSON.stringify({name, units, breaks}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
