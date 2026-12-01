// Replay with node change_set_rebase_geometry.mjs ARCHIVE_ROOT. Both archives must be local.
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from '../../../parity-tests/tests/fixtures/editor_line_offsets.mjs';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const archives = resolve(process.argv[2]);
realpathSync(join(archives, '@codemirror__state', 'state-6.7.6.tgz'));
realpathSync(join(archives, '@marijn__find-cluster-break', 'find-cluster-break-1.0.4.tgz'));
const root = mkdtempSync(join(realpathSync(tmpdir()), 'change-set-rebase-geometry-'));
try {
    const {pins, load} = pinnedModules(archives, root);
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    assert.equal(pins.get('@marijn/find-cluster-break').version, '1.0.4');
    const {ChangeSet, EditorSelection, EditorState, MapMode, StateEffect} = await load('@codemirror/state');
    const source = 'a💡bc\r\nz';
    const {units} = projectedOffsets(source);
    const state = EditorState.create({
        doc: source,
        selection: EditorSelection.create([EditorSelection.cursor(0), EditorSelection.cursor(units)], 1),
        extensions: EditorState.allowMultipleSelections.of(true),
    });
    const raw = doc => doc.sliceString(0, doc.length, '\r\n');
    assert.equal(raw(state.doc), source);
    const tracked = StateEffect.define({map({id, at}, changes) {
        const mapped = changes.mapPos(at, -1, MapMode.TrackDel);
        return mapped == null ? undefined : {id, at: mapped};
    }});
    function wireBytes(changes, text) {
        const {byteAt} = projectedOffsets(text);
        let pos = 0;
        return changes.toJSON().map(part => {
            const end = pos + (typeof part === 'number' ? part : part[0]);
            const len = byteAt(end) - byteAt(pos);
            pos = end;
            return typeof part === 'number' ? len : [len, ...part.slice(1)];
        });
    }
    function snapshot(spec) {
        const result = raw(spec.changes.apply(state.doc));
        const {byteAt} = projectedOffsets(result);
        return {
            result,
            wire: wireBytes(spec.changes, source),
            effects: spec.effects.map(({value: {id, at}}) => [id, byteAt(at)]),
            selection: {ranges: spec.selection.ranges.map(({anchor, head}) => ({
                anchor: byteAt(anchor), head: byteAt(head),
            })), main: spec.selection.mainIndex},
        };
    }
    const split = [1, [2], [1], 3];
    for (const [id, a, b, positions] of [
        ['split-deletions-empty-tail', split, [7], [1, 3, 4, 6]],
        ['split-deletions-split-gap-tail', split, [3, 4], [1, 3, 4, 6]],
        ['split-deletions-edit-tail', split, [6, [1, 'YZ']], [1, 3, 4, 8]],
        ['joined-deletion-empty-tail', [1, [3], 3], [7], [1, 3, 4, 6]],
        ['split-insertions-empty-tail', [1, [0, 'X'], [0, 'Y'], 6], [7], [1, 3, 4, 6]],
    ]) {
        const first = ChangeSet.fromJSON(a), second = ChangeSet.fromJSON(b);
        const {byteAt} = projectedOffsets(raw(second.apply(state.doc)));
        const firstEffects = [tracked.of({id: 'first', at: 0})];
        const secondEffects = positions.map((at, i) => tracked.of({id: `later-${i}`, at}));
        const combined = state.changeByRange(range => range.from === 0
            ? {changes: first, range: EditorSelection.cursor(0), effects: firstEffects}
            : {changes: second, range: EditorSelection.cursor(second.newLength), effects: secondEffects});
        const tr = state.update({changes: first, effects: firstEffects}, {
            changes: second, selection: EditorSelection.single(second.newLength), effects: secondEffects,
        });
        console.log(JSON.stringify({id, source, first: wireBytes(first, source), second: wireBytes(second, source),
            laterEffects: secondEffects.map(({value: {id, at}}) => [id, byteAt(at)]),
            laterEnd: byteAt(second.newLength), byRange: snapshot(combined), merged: snapshot(tr)}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
