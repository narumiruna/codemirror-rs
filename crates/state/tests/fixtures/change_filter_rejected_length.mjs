// From the repository root: node crates/state/tests/fixtures/change_filter_rejected_length.mjs ARCHIVE_ROOT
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
const root = mkdtempSync(join(realpathSync(tmpdir()), 'change-filter-rejected-length-'));
try {
    const {pins, load} = pinnedModules(archives, root);
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    assert.equal(pins.get('@marijn/find-cluster-break').version, '1.0.4');
    const {EditorState, MapMode, StateEffect} = await load('@codemirror/state');
    const marker = StateEffect.define({map(at, changes) {
        return changes.mapPos(at, -1, MapMode.TrackDel) ?? undefined;
    }});
    const reject = EditorState.changeFilter.of(() => false);
    const errorName = run => {
        try { run(); } catch (error) { return error.name; }
        return null;
    };
    for (const [name, source, peer, change, head, marks] of [
        ['replacement', 'a💡bc\r\nδε\n', 'z🦊xy\nηθ\r\n', {from: 1, to: 4, insert: 'Ω!'}, 3, [1, 2, 3, 8]],
        ['no-edit', 'é\r\n💡\n', 'ñ\n🦊\r\n', null, 4, [0, 4, 5]],
        ['empty-source', '', '', {from: 0, insert: '💡'}, 2, [0, 2]],
    ]) {
        const base = EditorState.create({doc: source, extensions: reject});
        const original = projectedOffsets(source);
        const proposed = base.update({changes: change, filter: false});
        const newDoc = projectedOffsets(projectInput(source, proposed));
        const tr = base.update({changes: change, selection: {anchor: head}, effects: marks.map(at => marker.of(at))});
        assert.equal(tr.newDoc.toString(), base.doc.toString());
        const {changes} = tr;
        const reuse = text => {
            const state = EditorState.create({doc: text});
            return errorName(() => state.update({changes}).newDoc);
        };
        const wrong = [source + 'x'];
        if (source) wrong.unshift('');
        console.log(JSON.stringify({name, source, peer, wrong, edit: change &&
            [original.byteAt(change.from), original.byteAt(change.to ?? change.from), change.insert],
            head: newDoc.byteAt(head), marks: marks.map(at => newDoc.byteAt(at)),
            result: projectInput(source, tr), selection: original.byteAt(tr.newSelection.main.head),
            effects: tr.effects.map(({value}) => original.byteAt(value)), empty: changes.empty,
            wire: changes.toJSON().map(at => original.byteAt(at)),
            end: original.byteAt(changes.mapPos(base.doc.length)),
            pastEnd: errorName(() => changes.mapPos(base.doc.length + 1)),
            sameLength: reuse(peer), wrongLength: wrong.map(reuse)}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
