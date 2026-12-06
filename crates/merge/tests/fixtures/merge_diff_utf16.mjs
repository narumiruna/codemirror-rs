// From the repository root:
// node crates/merge/tests/fixtures/merge_diff_utf16.mjs <archive-dir> [--audit | --audit-expanded]
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

function* cases() {
    for (const [name, a, b] of [
        ['equal', '\ud800\ufffd\r\n😀\udfff', '\ud800\ufffd\r\n😀\udfff'],
        ['lone-high', '\ud800', '\ud801'],
        ['lone-low', '\udc00', '\udc01'],
        ['not-replacement-character', '\ud800x\udfff\u0000\ue000', '\ufffdx\ufffd\u0000\ue000'],
        ['shared-high-in-pair', 'a😀', '😁a'],
        ['shared-low-in-pair', 'a😀', '🨀a'],
        ['bisection-at-trimmed-pair-end', '\ud800\r\udc00', 'a\ud800\udc00'],
        ['lone-high-in-pair', '\ud83d', '-😀-'],
        ['lone-low-in-pair', '\ude00', '-😀-'],
        ['unchanged-pair-next-to-lone', 'é\ud801😀\r\n!', 'é\ud802😀\r\n!'],
        ['lone-surrogate-word-scan', 'pre\ud800alpha end', 'pre\ud800omega end'],
        ['lone-low-word-scan', 'alpha\udfff end', 'omega\udfff end'],
        ['word-zero-and-tab', ' \t0éalpha\t', ' \t0éomega\t'],
        ['word-astral-letter', 'ab𐐀éz', 'ab𐐀xz'],
        ['word-eight-symbol-limit', 'a𐐀bcdefgX12345678', 'a𐐀bcdefgY12345678'],
        ['gap-one-lone-and-one-lf', 'X\ud800\nY', 'A\ud800\nB'],
        ['gap-cr-lf', 'A\r\nB', 'C\r\nD'],
        ['gap-cr-lf-plus-lone', 'A\r\n\udfffB', 'C\r\n\udfffD'],
        ['gap-pair-plus-space', 'A😀 B', 'C😀 D'],
        ['cr-versus-lf', 'abc\rdef\n\udfff', 'abc\ndef\r\udfff'],
        ['line-shift-at-lf', '--.\ud800?', '--.WXYZ\r\n.\ud800?'],
        ['no-line-shift-at-cr', '--.\ud800?', '--.WXYZ\r.\ud800?'],
        ['short-insert-three-units', 'abcd', 'ab😀\udfffcd'],
        ['expand-insert-four-units', 'abcd', 'ab😀\udfffQcd'],
        ['repeated-quarter-seed', 'A\ud800\r😀\r\ud800\r😀\r\ud800Z', 'B\ud800\r😀\r\ud800\r😀\r\ud800\r😀Y'],
        // A cut inside the last pair advances into the trimmed suffix.
        // The leading window can contain an edit with an unchanged gap.
        ['rounded-tail-containment', '\ud800a\udc00', 'a\ud800\ud800\udc00'],
        ['rounded-tail-second-bisection', '\ud800aa\udc00', 'a\ud800\udc00'],
        ['rounded-tail-repeated-high', '\ud800\ud800\n\udc00', '\r\ud800\udc00'],
    ]) {
        yield [name, a, b];
        if (a !== b) yield [`${name}-reverse`, b, a];
    }
    // At scanLimit 18 the Myers size cutoff is 9 * 16 = 144 units.
    // Every marker stops a quarter seed. Both variants have the same
    // number of code points, but replacing a lone surrogate with a pair
    // crosses the cutoff. CR and LF must each count as a unit.
    const run = '\ud800\r\n'.repeat(11) + 'éé';
    const body = (mark, first) => [mark, first, mark, run, mark, run, mark, run.slice(1), mark].join('');
    for (const [name, first] of [['myers-at-limit', run], ['myers-over-limit', '😀' + run.slice(1)]]) {
        yield [name, body('X', first), body('Y', first), 18];
    }
    // At scanLimit 10, the coarse seed floor is 50 and the size ceiling
    // is 5 * 64 = 320 units. The repeated CRLF is literal on both sides.
    const island = '\r\n\udfff'.repeat(17) + '??';
    const coarse = (pad, end) => pad.repeat(53) + island + pad.repeat(213) + end;
    for (const [name, last] of [['coarse-at-limit', '\ud800'], ['coarse-over-limit', '😀']]) {
        yield [name, coarse('A', last), coarse('B', 'BB'), 10];
    }
    const nearFloor = (pad, length) => pad.repeat(49) + island + pad.repeat(length - 49 - island.length);
    for (const length of [299, 300]) {
        yield [`coarse-floor-${length}`, nearFloor('A', length), nearFloor('B', length), 10];
    }
    yield ['zero-limit-retains-seed', 'A\ud800\r\n\udfffZ', 'B\ud800\r\n\udfffY', 0];
    yield ['zero-limit-replaces', 'A\ud800', 'B\udfff', 0];

    // A deletion after a seed can start inside a shared surrogate pair.
    yield ['pair-edge-after-seed', '\udc00\ud801\udc00\udc00', '\udfff 0\udc00\ud801\udc00'];
    yield ['pair-edge-at-zero-limit', 'éé\ud801\udc00\udc00', '\ud801éé\ud801\udc00', 0];
    yield ['pair-edge-joins-display',
        '\r\ud801\udc00 0\udfff\r\udc00é\ud801\udc00\udc00\r\ud801\ufffd\udfff\r\ufffd \ud800éb\n',
        '\udfff\rb\ud800\udc00\ud800bé\ud801\udc00\udfff', 32];
    yield ['pair-edge-equal-offsets', 'Xéé\ud801\udc00\udc00', 'Yéé\ud801\udc00'];
    yield ['pair-edge-different-low', 'éé\ud801\udc00\udc01', '\ud801éé\ud801\udc01', 0];
    yield ['pair-edge-insertion', '\ud801éé\ud801\udc00', 'éé\ud801\udc00\udc00', 0];
    // The shared low surrogate trims from the end. Containment matches
    // the high unit, which normalization then absorbs into the deletion.
    yield ['pair-edge-after-containment', 'a\ud800\udc00\udc00', '\ud800\udc00'];

    // These rounded legs either stop, retain gaps, or split again through
    // a seed. The expanded cases exercise rounding on A as well as B.
    for (const row of mixedAudit()) {
        if (['mixed-32-185', 'mixed-500-148', 'mixed-500-208'].includes(row[0])) yield row;
    }
    for (const row of mixedAudit(4000)) {
        if (['mixed-500-2926', 'mixed-500-3630', 'mixed-500-3964'].includes(row[0])) yield row;
    }
}

function* audit(expanded) {
    let level = [''], inputs = [...level];
    for (let i = 0; i < (expanded ? 4 : 3); i++) {
        level = level.flatMap(text => alphabet.map(unit => text + unit));
        inputs.push(...level);
    }
    for (const [i, a] of inputs.entries()) {
        for (const [j, b] of inputs.entries()) yield [`short-${i}-${j}`, a, b];
    }
    yield* mixedAudit(expanded ? 4000 : 400);
}

const alphabet = ['a', '\ud800', '\udc00', '\r', '\n'];

function* mixedAudit(count = 400) {
    const mixed = [...alphabet, '\ud801', '\udfff', 'b', '0', ' ', '\ufffd', 'é', '𐐀'];
    let seed = 19;
    const next = n => {
        seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
        return (seed >>> 16) % n;
    };
    const units = size => Array.from({length: size}, () => mixed[next(mixed.length)]);
    for (const scanLimit of [0, 4, 12, 32, 500]) {
        for (let i = 0; i < count; i++) {
            const a = units(next(60)), b = i % 2 ? [...a] : units(next(60));
            if (i % 2) for (let j = 0; j < 3; j++) b.splice(next(b.length + 1), next(5), ...units(next(5)));
            yield [`mixed-${scanLimit}-${i}`, a.join(''), b.join(''), scanLimit];
        }
    }
}

function ranges(a, b, changes, context) {
    let endA = 0, endB = 0;
    const result = changes.map(({fromA, toA, fromB, toB}) => {
        assert.ok(endA <= fromA && fromA <= toA && toA <= a.length, context);
        assert.ok(endB <= fromB && fromB <= toB && toB <= b.length, context);
        assert.equal(a.slice(endA, fromA), b.slice(endB, fromB), context);
        endA = toA;
        endB = toB;
        return [fromA, toA, fromB, toB];
    });
    assert.equal(a.slice(endA), b.slice(endB), context);
    return result;
}

const mode = process.argv[3];
assert.ok(process.argv.length === 3 || process.argv.length === 4 &&
    ['--audit', '--audit-expanded'].includes(mode));
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'merge-diff-utf16.'));
try {
    const {load, pins} = pinnedModules(archives, scratch, {offline: true});
    // Require the local archives for the pinned Merge dependency closure.
    // The shared loader verifies SHA-512 before extracting any archive.
    for (const name of ['@codemirror/merge', '@codemirror/language', '@codemirror/state',
        '@codemirror/streamparser', '@codemirror/view', '@lezer/common', '@lezer/highlight',
        '@lezer/lr', '@marijn/find-cluster-break', 'crelt', 'style-mod', 'w3c-keyname']) {
        const pin = pins.get(name);
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${pin.version}.tgz`);
        assert.ok(existsSync(file), `missing offline archive: ${file}`);
    }
    const {diff, presentableDiff} = await load('@codemirror/merge');
    const codeUnits = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
    for (const [name, a, b, scanLimit = 500] of mode ? audit(mode === '--audit-expanded') : cases()) {
        const input = {name, a: codeUnits(a), b: codeUnits(b), scanLimit};
        try {
            const raw = ranges(a, b, diff(a, b, {scanLimit}), `${name} raw`);
            const display = ranges(a, b, presentableDiff(a, b, {scanLimit}), `${name} display`);
            console.log(JSON.stringify({...input, raw, display}));
        } catch (error) {
            // Some malformed inputs recurse without advancing in the pin.
            // Emit the inputs so the native invariant can still be checked.
            if (!mode) throw error;
            if (error instanceof RangeError && error.message.includes('Maximum call stack size exceeded')) {
                console.log(JSON.stringify({...input, upstreamError: 'stack overflow'}));
            } else if (error.code === 'ERR_ASSERTION') {
                console.log(JSON.stringify({...input, upstreamError: 'invalid ranges or gaps'}));
            } else {
                throw error;
            }
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
