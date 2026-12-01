// From the repository root: node crates/state/tests/fixtures/change_filter_point_protection.mjs ARCHIVE_ROOT
// Both archives must already exist locally.
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from '../../../parity-tests/tests/fixtures/editor_line_offsets.mjs';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const archives = resolve(process.argv[2]);
realpathSync(join(archives, '@codemirror__state', 'state-6.7.6.tgz'));
realpathSync(join(archives, '@marijn__find-cluster-break', 'find-cluster-break-1.0.4.tgz'));
const root = mkdtempSync(join(realpathSync(tmpdir()), 'change-filter-point-protection-'));
try {
    const {pins, load} = pinnedModules(archives, root);
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    assert.equal(pins.get('@marijn/find-cluster-break').version, '1.0.4');
    const {EditorState, MapMode} = await load('@codemirror/state');
    const source = 'a💡bc\r\nz';
    const {byteAt: oldByte} = projectedOffsets(source);
    const probes = [1, 3, 4, 5, 6, 7];
    const cursor = 3;
    const replace = {from: 1, to: 5, insert: 'Ω🦊'};
    for (const [id, lists, edit = replace, filter = true] of [
        ['empty-list', [[]]],
        ['interior-point', [[3, 3]]],
        ['two-interior-points', [[3, 3], [4, 4]]],
        ['edge-points', [[1, 1, 5, 5]]],
        ['interior-point-on-deletion', [[3, 3]], {...replace, insert: ''}],
        ['point-before-span', [[3, 3, 4, 5]]],
        ['point-at-insertion', [[3, 3]], {from: 3, to: 3, insert: 'Ω'}],
        ['bypass-point', [[3, 3]], replace, false],
    ]) {
        const state = EditorState.create({doc: source, selection: {anchor: cursor},
            extensions: lists.map(ranges => EditorState.changeFilter.of(() => ranges))});
        const tr = state.update({changes: edit, filter});
        const result = projectInput(source, tr);
        const {byteAt: newByte} = projectedOffsets(result);
        const accepted = [];
        tr.changes.iterChanges((from, to, _fromNew, _toNew, text) => {
            accepted.push([oldByte(from), oldByte(to), text.toString()]);
        }, true);
        const mapped = probes.map(pos => [MapMode.Simple, MapMode.TrackDel].flatMap(mode =>
            [-1, 1].map(assoc => {
                const mapped = tr.changes.mapPos(pos, assoc, mode);
                return mapped === null ? null : newByte(mapped);
            })));
        console.log(JSON.stringify({id, source, lists: lists.map(ranges => {
            const bytes = ranges.map(oldByte);
            return Array.from({length: bytes.length / 2}, (_, i) => bytes.slice(i * 2, i * 2 + 2));
        }), edit: [oldByte(edit.from), oldByte(edit.to), edit.insert], filter,
            probes: probes.map(oldByte), cursor: oldByte(cursor), accepted, mapped, result,
            head: newByte(tr.state.selection.main.head)}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
