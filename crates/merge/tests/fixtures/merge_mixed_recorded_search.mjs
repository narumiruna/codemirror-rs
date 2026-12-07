// From the repository root:
// node crates/merge/tests/fixtures/merge_mixed_recorded_search.mjs <archive-dir> > crates/merge/tests/fixtures/merge_mixed_recorded_search.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const head = 'header 🧭';
const longHead = `${head} ${'x'.repeat(640)}`;
const cases = [
    ['long common header, changed blank line', `${longHead}\n\r\na\r\n\r\n`, `${longHead}\na\r\na\r\n`],
    ['long common header, preserve unequal break', `${longHead}\nα\r\nkeep!`, `${longHead}\nα\nkeep!`, true],
    ['LF header, repeated CRLF lines', `${head}\n\r\na\r\n\r\n`, `${head}\na\r\na\r\n`],
    ['LF header, unterminated CRLF tail', `${head}\n\r\na\r\na`, `${head}\naa\r\na\r\n`],
    ['LF trailer after repeated CRLF lines', `${head}\r\n\r\na\r\n\r\nkeep!\n`, `${head}\r\na\r\na\r\nkeep!\n`],
    ['asymmetric recorded breaks within the chunk', `${head}\n\r\na\r\n\r\n`, `${head}\na\na\r\n`],
    // Keep edits to line endings visible using the pinned explicit-LF model,
    // which exposes the CR as content to the diff.
    ['preserve unequal separator bytes', `${head}\nα\r\nkeep!`, `${head}\nα\nkeep!`, true],
    ['unequal separator after a content edit', `${head}\nα[old]\r\nkeep!`, `${head}\nα[new]\nkeep!`, true],
];

function offsets(raw, explicit) {
    const map = new Map([[0, 0]]);
    let pos = 0, bytes = 0;
    for (const part of raw.matchAll(explicit ? /[\s\S]/gu : /\r\n|[\s\S]/gu)) {
        const unit = part[0];
        pos += !explicit && unit === '\r\n' ? 1 : unit.length;
        map.set(pos, bytes += Buffer.byteLength(unit));
    }
    return at => {
        assert(map.has(at), `not a scalar boundary: ${at}`);
        return map.get(at);
    };
}

const scratch = mkdtempSync(join(tmpdir(), 'merge-mixed-recorded-search.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {Chunk, diff} = await load('@codemirror/merge');
    const {ChangeSet, Text} = await load('@codemirror/state');
    const config = {scanLimit: 500};
    for (const [name, a, b, explicit = false] of cases) {
        const raw = [a, b];
        const doc = text => Text.of(text.split(explicit ? /\n/ : /\r\n|\n/));
        const docs = raw.map(doc);
        const [A, B] = raw.map(text => offsets(text, explicit));
        const snapshot = chunks => chunks.map(ch => ({
            ranges: [A(ch.fromA), A(Math.min(ch.toA, docs[0].length)),
                B(ch.fromB), B(Math.min(ch.toB, docs[1].length))],
            changes: ch.changes.map(c => [A(ch.fromA + c.fromA), A(ch.fromA + c.toA),
                B(ch.fromB + c.fromB), B(ch.fromB + c.toB)]),
            precise: ch.precise,
        }));
        const chunks = snapshot(Chunk.build(...docs, config));
        assert.equal(chunks.length, 1, name);
        const updates = docs.map((target, side) => {
            const from = head.indexOf('🧭');
            const before = raw.slice();
            before[side] = before[side].replace('🧭', 'x');
            const previous = before.map(doc);
            const changes = ChangeSet.of({from, to: from + 1, insert: '🧭'}, previous[side].length);
            assert.equal(changes.apply(previous[side]).toString(), target.toString());
            const update = side === 0 ? Chunk.updateA : Chunk.updateB;
            const updated = update(Chunk.build(...previous, config), ...docs, changes, config);
            assert.deepEqual(snapshot(updated), chunks, name);
            const at = Buffer.byteLength(head.slice(0, from));
            return {before, edit: [at, at + 1, '🧭']};
        });
        const [rawA, rawB] = raw.map(text => offsets(text, true));
        const rawDiff = diff(a, b, config).map(c => [rawA(c.fromA), rawA(c.toA), rawB(c.fromB), rawB(c.toB)]);
        console.log(JSON.stringify({name, raw, chunks, updates, rawDiff}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
