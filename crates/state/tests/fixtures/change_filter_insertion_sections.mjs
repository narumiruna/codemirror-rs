// Replay with node change_filter_insertion_sections.mjs ARCHIVE_ROOT. Both archives must be local.
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from '../../../parity-tests/tests/fixtures/editor_line_offsets.mjs';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const archives = resolve(process.argv[2]);
realpathSync(join(archives, '@codemirror__state', 'state-6.7.6.tgz'));
realpathSync(join(archives, '@marijn__find-cluster-break', 'find-cluster-break-1.0.4.tgz'));
const root = mkdtempSync(join(tmpdir(), 'change-filter-insertion-sections-'));
try {
    const {pins, load} = pinnedModules(archives, root);
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    assert.equal(pins.get('@marijn/find-cluster-break').version, '1.0.4');
    const {ChangeSet, EditorState, MapMode, StateEffect} = await load('@codemirror/state');
    const source = 'a💡bc\nz';
    // fromJSON, unlike ChangeSet.of, can keep separate insertions at one position.
    const input = [1, [0, 'é'], [0, '🦊'], 3, [0, 'Ω'], [0, '!'], 3];
    const changes = ChangeSet.fromJSON(input);
    const candidate = changes.apply(EditorState.create({doc: source}).doc).toString();
    const {byteAt: oldByte} = projectedOffsets(source);
    const {byteAt: candidateByte} = projectedOffsets(candidate);
    const marker = StateEffect.define({map(pos, desc) {
        return desc.mapPos(pos, -1, MapMode.TrackDel) ?? undefined;
    }});
    const seams = [candidate.indexOf('🦊'), candidate.indexOf('!')];
    for (const [id, protect, filter = true] of [
        ['allow', true],
        ['bypass', [], false],
        ['empty-protection', []],
        ['protected-interior', [0, 3]],
        ['protected-endpoints', [1, 4]],
    ]) {
        const state = EditorState.create({doc: source, extensions: EditorState.changeFilter.of(() => protect)});
        const tr = state.update({changes, filter,
            selection: {anchor: seams[1]}, effects: seams.map(pos => marker.of(pos))});
        const result = tr.newDoc.toString();
        const {byteAt: newByte} = projectedOffsets(result);
        const markPositions = tr.effects.map(effect => effect.value);
        const inverse = tr.changes.invertedDesc;
        console.log(JSON.stringify({id, source, input, filter,
            protect: protect === true ? true : Array.from({length: protect.length / 2}, (_, i) =>
                protect.slice(i * 2, i * 2 + 2).map(oldByte)),
            inputEffects: seams.map(candidateByte),
            result, wire: tr.changes.toJSON(), head: newByte(tr.newSelection.main.head),
            effects: markPositions.map(newByte),
            invertTrackDel: markPositions.map(pos => {
                const mapped = inverse.mapPos(pos, -1, MapMode.TrackDel);
                return mapped === null ? null : oldByte(mapped);
            })}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
