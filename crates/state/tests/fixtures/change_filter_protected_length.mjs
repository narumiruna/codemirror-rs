// From the repository root: node crates/state/tests/fixtures/change_filter_protected_length.mjs ARCHIVE_ROOT
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const archives = resolve(process.argv[2]);
realpathSync(join(archives, '@codemirror__state/state-6.7.6.tgz'));
realpathSync(join(archives, '@marijn__find-cluster-break/find-cluster-break-1.0.4.tgz'));
const root = mkdtempSync(join(realpathSync(tmpdir()), 'change-filter-protected-length-'));
try {
    const {pins, load} = pinnedModules(archives, root);
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    assert.equal(pins.get('@marijn/find-cluster-break').version, '1.0.4');
    const {EditorState} = await load('@codemirror/state');
    const byteAt = (text, pos) => Buffer.byteLength(text.slice(0, pos));
    const errorName = run => {
        try { run(); } catch (error) { return error.name; }
        return null;
    };
    for (const [id, source, peer, protect, edit] of [
        ['partial-replacement', 'é😀bcZ', 'ñ🦊xyQ', [3, 4], {from: 1, to: 5, insert: '界!'}],
        ['all-edits-blocked', 'é😀bcZ', 'ñ🦊xyQ', [1, 5], {from: 3, to: 5, insert: '!'}],
        ['empty-protection', 'é😀bcZ', 'ñ🦊xyQ', [], {from: 1, to: 1, insert: '界!'}],
        ['empty-document', '', '', [], undefined],
    ]) {
        const observations = [];
        const observe = (phase, tr) => {
            const pastEnd = errorName(() => tr.changes.mapPos(tr.startState.doc.length + 1));
            observations.push([phase, tr.changes.toJSON(), pastEnd]);
        };
        const state = EditorState.create({doc: source, extensions: [
            EditorState.changeFilter.of(() => protect),
            EditorState.transactionFilter.of(tr => { observe('filter', tr); return tr; }),
            EditorState.transactionExtender.of(tr => { observe('extender', tr); return null; }),
        ]});
        const proposed = state.changes(edit).apply(state.doc);
        const tr = state.update({changes: edit, selection: {anchor: proposed.length}});
        const {changes} = tr;
        const applyTo = text => {
            const other = EditorState.create({doc: text});
            return other.update({changes}).newDoc.toString();
        };
        const wrong = source ? [source.slice(0, -1), source + 'x'] : ['x'];
        console.log(JSON.stringify({
            id, source, peer, wrong, observations,
            protection: protect.map(at => byteAt(source, at)),
            edit: edit ? [byteAt(source, edit.from), byteAt(source, edit.to), edit.insert] : null,
            proposedHead: byteAt(proposed.toString(), proposed.length),
            wire: changes.toJSON(), result: tr.newDoc.toString(),
            selection: byteAt(tr.newDoc.toString(), tr.newSelection.main.head),
            peerResult: applyTo(peer), rejection: wrong.map(text => errorName(() => applyTo(text))),
        }));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
