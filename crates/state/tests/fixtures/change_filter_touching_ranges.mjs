// Replay with node change_filter_touching_ranges.mjs ARCHIVE_ROOT. Both archives must be local.
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from '../../../parity-tests/tests/fixtures/editor_line_offsets.mjs';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const archives = resolve(process.argv[2]);
realpathSync(join(archives, '@codemirror__state', 'state-6.7.6.tgz'));
realpathSync(join(archives, '@marijn__find-cluster-break', 'find-cluster-break-1.0.4.tgz'));
const root = mkdtempSync(join(realpathSync(tmpdir()), 'change-filter-touching-ranges-'));
try {
    const {pins, load} = pinnedModules(archives, root);
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    assert.equal(pins.get('@marijn/find-cluster-break').version, '1.0.4');
    const {EditorState} = await load('@codemirror/state');
    const originalEndings = doc => doc.sliceString(0, doc.length, '\r\n');
    function selectionBytes({ranges, main}, source) {
        const {byteAt} = projectedOffsets(source);
        return {ranges: ranges.map(({anchor, head}) => ({anchor: byteAt(anchor), head: byteAt(head)})), main};
    }
    const source = 'a💡bc\r\nz';
    const {byteAt} = projectedOffsets(source);
    // An insertion at a shared endpoint tests whether filtering kept or joined
    // the two touching ranges. The other insertions test both outer endpoints.
    for (const [id, lists, points = [1, 3, 5], selection = {anchor: 8, head: 5}] of [
        ['one-list', [[1, 3, 3, 5]]],
        ['allow-is-not-a-range-list', [[1, 3, 3, 5], true]],
        ['two-lists', [[1, 3], [3, 5]]],
        ['empty-list-first', [[], [1, 3, 3, 5]]],
        ['empty-list-last', [[1, 3, 3, 5], []]],
        ['one-list-before-crlf', [[3, 5, 5, 6]], [3, 5, 6], {anchor: 9, head: 7}],
        ['two-lists-before-crlf', [[3, 5], [5, 6]], [3, 5, 6], {anchor: 9, head: 7}],
    ]) {
        const state = EditorState.create({doc: source, extensions: lists.map(ranges =>
            EditorState.changeFilter.of(() => ranges))});
        assert.equal(originalEndings(state.doc), source);
        const specs = points.map((from, index) => ({from, insert: ['S', 'X', 'E'][index]}));
        const changes = state.changes(specs);
        const candidate = originalEndings(changes.apply(state.doc));
        const tr = state.update({changes, selection, scrollIntoView: true});
        const result = originalEndings(tr.newDoc);
        const accepted = [];
        tr.changes.iterChanges((from, to, _fromB, _toB, insert) => {
            accepted.push([byteAt(from), byteAt(to), originalEndings(insert)]);
        }, true);
        console.log(JSON.stringify({id, source,
            lists: lists.map(list => list === true ? true : list.map(byteAt)),
            edits: specs.map(({from, insert}) => [byteAt(from), insert]),
            selection: selectionBytes({ranges: [selection], main: 0}, candidate),
            accepted, result, newSelection: selectionBytes(tr.newSelection.toJSON(), result),
            scroll: tr.scrollIntoView}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
