// node crates/collab/tests/fixtures/collab_utf16_early_origin.mjs <archive-root>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.ok(process.argv[2], 'pass the local archive root');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'collab-early-origin-'));
try {
    const {load, pins} = pinnedModules(archives, scratch);
    // Require local artifacts before invoking the loader, which verifies their SRI.
    for (const [name, version] of [['@codemirror/collab', '6.1.1'], ['@codemirror/state', '6.7.6'], ['@marijn/find-cluster-break', '1.0.4']]) {
        assert.equal(pins.get(name).version, version);
        assert.ok(existsSync(join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`)), name);
    }
    const {EditorState, StateField} = await load('@codemirror/state');
    const {collab, getSyncedVersion, sendableUpdates} = await load('@codemirror/collab');
    const observe = StateField.define({
        create: () => '',
        update(_previous, tr) {
            const queue = sendableUpdates(tr.state);
            const {origin} = queue.at(-1);
            assert.equal(origin, tr);
            const start = origin.startState;
            const result = origin.state;
            return [start.doc.toString(), start.selection.main.head, result.doc.toString(),
                result.selection.main.head, getSyncedVersion(result), queue.length].join('\t');
        },
    });
    const extension = collab({clientID: 'local', startVersion: 7});
    for (const [name, extensions] of [['observer first', [observe, extension]], ['collab first', [extension, observe]]]) {
        const start = EditorState.create({doc: 'ab', selection: {anchor: 1}, extensions});
        const result = start.update({changes: {from: 1, insert: 'X'}, selection: {anchor: 2}}).state;
        console.log(`${name}\t${result.field(observe)}`);
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
