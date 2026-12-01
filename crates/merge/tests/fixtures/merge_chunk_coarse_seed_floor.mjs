// Replay with Node and the offline SHA-512-pinned npm archive directory.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

function byteOffset(text, ending) {
    const offsets = new Map([[0, 0]]);
    let units = 0, bytes = 0;
    for (const scalar of text) {
        units += scalar.length;
        bytes += Buffer.byteLength(scalar === '\n' ? ending : scalar);
        offsets.set(units, bytes);
    }
    return pos => {
        assert.ok(offsets.has(pos), `not a scalar boundary: ${pos}`);
        return offsets.get(pos);
    };
}

const scratch = mkdtempSync(join(tmpdir(), 'merge-coarse-seed-floor.'));
try {
    assert.equal(process.argv.length, 3, 'supply the offline archive directory');
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {ChangeSet, Text} = await load('@codemirror/state');
    const {Chunk, presentableDiff} = await load('@codemirror/merge');
    const scanLimit = 10, config = {scanLimit};
    const lead = 'lead 🍎\n', tail = '\ntail';
    // The shared island is wide enough for a coarse seed but not a quarter seed.
    // Its six line breaks put a 299-unit region above 300 only as a raw string.
    const island = ['..🍋......', ...Array(6).fill('........')].join('\n');
    for (const [name, ending, lenA, lenB] of [
        ['LF below floor', '\n', 299, 299],
        ['CRLF below floor', '\r\n', 299, 299],
        ['LF at floor', '\n', 300, 300],
        ['CRLF at floor', '\r\n', 300, 300],
        ['CRLF shorter A', '\r\n', 299, 306],
        ['CRLF shorter B', '\r\n', 306, 299],
    ]) {
        const body = (marker, len) => marker.repeat(49) + island + marker.repeat(len - 49 - island.length);
        const bodies = [body('#', lenA), body('@', lenB)];
        const strings = bodies.map(body => lead + body + tail);
        const docs = strings.map(text => Text.of(text.split('\n')));
        const [a, b] = strings.map(text => text.replaceAll('\n', ending));
        const [offsetA, offsetB] = strings.map(text => byteOffset(text, ending));
        const convert = (changes, pa, pb, offA = 0, offB = 0) => changes.map(ch => [
            pa(offA + ch.fromA), pa(offA + ch.toA), pb(offB + ch.fromB), pb(offB + ch.toB),
        ]);
        const geometry = chunks => chunks.map(({fromA, toA, fromB, toB, changes, precise}) => ({
            ranges: [offsetA(fromA), offsetA(Math.min(toA, docs[0].length)),
                offsetB(fromB), offsetB(Math.min(toB, docs[1].length))],
            changes: convert(changes, offsetA, offsetB, fromA, fromB),
            precise,
        }));
        const chunks = geometry(Chunk.build(...docs, config));
        const edits = [];
        for (const [i, update] of [Chunk.updateA, Chunk.updateB].entries()) {
            const previous = docs[1 - i];
            const from = lead.length, to = previous.length - tail.length;
            const change = ChangeSet.of({from, to, insert: bodies[i]}, previous.length);
            assert.ok(change.apply(previous).eq(docs[i]), name);
            assert.deepEqual(geometry(update([], ...docs, change.desc, config)), chunks, name);
            const [before, after] = i ? [offsetA, offsetB] : [offsetB, offsetA];
            edits.push([before(from), before(to), after(from + bodies[i].length)]);
        }
        const raw = convert(presentableDiff(a, b, config), byteOffset(a, '\n'), byteOffset(b, '\n'));
        assert.equal(chunks.length, Math.min(lenA, lenB) < 300 ? 1 : 2, name);
        console.log(JSON.stringify({name, a, b, scanLimit, chunks, raw, edits}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
