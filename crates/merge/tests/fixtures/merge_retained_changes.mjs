// From the repository root:
// node crates/merge/tests/fixtures/merge_retained_changes.mjs <archive-dir> > crates/merge/tests/fixtures/merge_retained_changes.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'merge-retained-changes.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {acceptChunk, getChunks, getOriginalDoc, originalDocChangeEffect, rejectChunk, unifiedMergeView} =
        await load('@codemirror/merge');
    const {EditorState} = await load('@codemirror/state');
    const pad = 'α-safe-12\n';
    const repeat = 140;
    const template = ['A', 'B'].map(side => `left 🚲 ${side}\n{pad}center ${side}\nlocal\nneighbor\nmarker dog\n{pad}right ${side}\nfinish`);
    const needle = 'dog', insert = 'lions 🦁';
    for (const [separator, edited] of [['\n', 'B'], ['\r\n', 'A']]) {
        const docs = template.map(text => text.replaceAll('{pad}', pad.repeat(repeat)).replaceAll('\n', separator));
        const lineSeparator = EditorState.lineSeparator.of(separator);
        const original = EditorState.create({doc: docs[0], extensions: lineSeparator}).doc;
        const host = {
            state: EditorState.create({doc: docs[1], extensions: [lineSeparator, unifiedMergeView({original})]}),
            dispatch(spec) { this.state = this.state.update(spec).state; },
        };
        const currentDocs = () => [getOriginalDoc(host.state), host.state.doc];
        const steps = [];
        let previous = [];
        function record(action) {
            const {chunks} = getChunks(host.state);
            const [a, b] = currentDocs();
            const bytes = (doc, at) => Buffer.byteLength(doc.sliceString(0, Math.min(doc.length, at), separator));
            const spans = (fromA, toA, fromB, toB) => [bytes(a, fromA), bytes(a, toA), bytes(b, fromB), bytes(b, toB)];
            steps.push({action, sameList: chunks === previous, chunks: chunks.map(c => ({
                previous: previous.findIndex(old => old.changes === c.changes),
                range: spans(c.fromA, c.toA, c.fromB, c.toB),
                changes: c.changes.map(ch => spans(c.fromA + ch.fromA, c.fromA + ch.toA, c.fromB + ch.fromB, c.fromB + ch.toB)),
            }))});
            previous = chunks;
        }
        const side = Number(edited === 'B');
        const edit = spec => {
            if (side) host.dispatch({changes: spec});
            else {
                const changes = EditorState.create({doc: currentDocs()[0], extensions: lineSeparator}).changes(spec);
                host.dispatch({effects: originalDocChangeEffect(host.state, changes)});
            }
        };
        record('build');
        host.dispatch({selection: {anchor: 1}});
        record('selection');
        const from = currentDocs()[side].toString().indexOf(needle);
        edit({from, to: from + needle.length, insert});
        record('insert');
        // The last chunk moves and changes index. The center chunk remains
        // value-equal, but is rebuilt inside the diff window.
        assert.notEqual(steps[2].chunks[3].range[2 * side], steps[1].chunks[2].range[2 * side]);
        const {fromB} = getChunks(host.state).chunks[2];
        assert((side ? rejectChunk : acceptChunk)(host, fromB));
        assert.deepEqual(currentDocs().map(doc => doc.sliceString(0, doc.length, separator)), docs);
        record('restore');
        edit({from: 0, to: currentDocs()[side].length, insert: docs[side].replace('finish', 'final')});
        record('replace');
        assert.deepEqual(steps.map(step => step.chunks.map(c => c.previous)), [
            [-1, -1, -1], [0, 1, 2], [0, -1, -1, 2], [0, -1, 3], [-1, -1, -1],
        ]);
        assert.deepEqual(steps.map(step => step.sameList), [false, true, false, false, false]);
        for (const key of ['range', 'changes']) assert.deepEqual(steps[2].chunks[1][key], steps[1].chunks[1][key]);
        console.log(JSON.stringify({separator, edited, pad, repeat, template, needle, insert, steps}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
