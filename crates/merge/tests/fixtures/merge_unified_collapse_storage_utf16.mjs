// node merge_unified_collapse_storage_utf16.mjs <offline npm archives>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide offline npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'merge-collapse-storage-units.'));
const units = line => line.split('').map(unit => unit.charCodeAt(0));
try {
    const {load, pins} = pinnedModules(archives, scratch);
    for (const {name, version, tarball} of pins.values()) {
        const file = tarball?.split('/').at(-1) ?? `${name.split('/').at(-1)}-${version}.tgz`;
        assert(existsSync(join(archives, name.replace('/', '__'), file)));
    }
    const {EditorState, Text, ChangeSet} = await load('@codemirror/state');
    const {EditorView} = await load('@codemirror/view');
    const {getOriginalDoc, originalDocChangeEffect, unifiedMergeView} = await load('@codemirror/merge');
    const collapseUnchanged = {margin: 1, minSize: 1};
    const read = state => {
        const hidden = [];
        for (const set of state.facet(EditorView.decorations)) if (typeof set !== 'function') {
            set.between(0, state.doc.length, (lo, hi, value) => {
                if (value.spec.widget?.type === 'collapsed-unchanged-code') hidden.push([lo, hi]);
            });
        }
        return hidden;
    };
    for (const [name, extra, from, to] of [
        ['strictly covers storage chunk', false, 4, 8],
        ['touches both storage chunk edges', false, 5, 6],
        ['covers one range but not its storage chunk', true, 4, 8],
    ]) {
        const [a, b] = [['a', 'b', 'c'], ['z', 'y', 'x']].map(([head, mid, tail]) =>
            Text.of([head, 'pp', '\ud800', 'qq', mid, ...(extra ? ['rr', '\udc00', 'ss', tail] : [])]));
        const start = EditorState.create({doc: b, extensions: unifiedMergeView({original: a, collapseUnchanged})});
        const changes = ChangeSet.of({from, to}, b.length);
        const end = start.update({changes, effects: originalDocChangeEffect(start, changes)}).state;
        console.log(JSON.stringify({name, deleted: [from, to], input: [a, b].map(doc => doc.toJSON().map(units)),
            before: read(start), after: read(end), output: [getOriginalDoc(end), end.doc].map(doc => doc.toJSON().map(units))}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
