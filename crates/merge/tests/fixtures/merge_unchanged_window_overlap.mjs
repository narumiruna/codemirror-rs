// From the repository root:
// node crates/merge/tests/fixtures/merge_unchanged_window_overlap.mjs <archive-dir> > crates/merge/tests/fixtures/merge_unchanged_window_overlap.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const scratch = mkdtempSync(join(realpathSync(tmpdir()), 'codemirror-merge-unchanged-overlap.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {diff, getChunks, rejectChunk, unifiedMergeView} = await load('@codemirror/merge');
    const {EditorState} = await load('@codemirror/state');
    const tail = 's'.repeat(1000) + 'c\n' + 'p'.repeat(1999) + '\nd';
    const a = 'A\n' + tail, b = 'B\n' + tail;
    const edits = [[1002, 1003, 'x'], [3004, 3005, 'y']];
    const changes = edits.map(([from, to, insert]) => ({from, to, insert}));
    const sampleAt = [0, 1002, 3004];
    for (const mode of ['default', 'traced']) {
        const calls = [];
        const diffConfig = mode === 'default' ? undefined : {override(a, b) {
            const changes = diff(a, b, {scanLimit: 500});
            calls.push({texts: [a, b], raw: changes.map(c => [c.fromA, c.toA, c.fromB, c.toB])});
            return changes;
        }};
        let state = EditorState.create({doc: b, extensions: unifiedMergeView({original: a, diffConfig})});
        const steps = [];
        let previous = [];
        function capture() {
            const {chunks} = getChunks(state);
            steps.push({
                calls: calls.splice(0).map(({texts, raw}) => ({
                    window: [a, state.doc.toString()].flatMap((doc, i) => {
                        const at = doc.indexOf(texts[i]);
                        assert(at >= 0 && at === doc.lastIndexOf(texts[i]));
                        return [at, at + texts[i].length];
                    }),
                    raw,
                })),
                chunks: chunks.map(c => ({
                    range: [c.fromA, Math.min(c.toA, a.length), c.fromB, Math.min(c.toB, state.doc.length)],
                    changes: c.changes.map(ch => [ch.fromA, ch.toA, ch.fromB, ch.toB]),
                    precise: c.precise,
                })),
                retained: chunks.map(c => previous.some(p => p.changes === c.changes)),
            });
            previous = chunks;
        }
        capture();
        state = state.update({changes}).state;
        capture();
        assert.deepEqual(steps[1].chunks.map(c => c.range), [
            [0, 2, 0, 2], [2, 1004, 2, 1004], [3004, 3005, 3004, 3005],
        ]);
        assert.deepEqual(steps[1].retained, [true, false, false]);
        if (mode === 'traced') assert.deepEqual(steps[1].calls.map(c => c.window), [
            [2, 2003, 2, 2003], [2004, 3005, 2004, 3005],
        ]);
        assert(rejectChunk({state, dispatch(spec) { state = state.update(spec).state; }}, 0));
        const sample = sampleAt.map(i => state.doc.sliceString(i, i + 1)).join('');
        assert.equal(sample, 'Axy');
        capture();
        console.log(JSON.stringify({mode, edits, steps, sampleAt, sample}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
