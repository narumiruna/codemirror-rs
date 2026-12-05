// node merge_unified_utf16.mjs <local npm archives>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const root = mkdtempSync(join(tmpdir(), 'unified-merge-unit-'));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
try {
    const {load, pins} = pinnedModules(archives, root);
    for (const {name, version} of pins.values()) {
        const archive = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(archive), `missing offline archive: ${archive}`);
    }
    const {ChangeSet, EditorState, Text, Transaction} = await load('@codemirror/state');
    const {acceptChunk, getChunks, getOriginalDoc, goToNextChunk, goToPreviousChunk, originalDocChangeEffect, rejectChunk, unifiedMergeView} = await load('@codemirror/merge');
    const docs = (original, draft) => [original.toJSON().map(units), draft.toJSON().map(units)];
    const chunkRows = chunks => chunks.map(ch => [ch.fromA, ch.toA, ch.fromB, ch.toB, ch.endA, ch.endB,
        ch.precise, ch.changes.map(c => [c.fromA,c.toA,c.fromB,c.toB])]);
    const change = (from, to, insert) => [from, to, units(insert)];
    for (const {name, original, draft, separator = '', steps, deny = false} of [
        {name: 'accept and reject opposite chunks', original: ['base😀\ud800', 'same', 'end\udc00'],
            draft: ['draft😀\udc00', 'same', 'changed\ud800'], steps: [
                {action: 'accept', at: 6}, {action: 'reject', at: 15}, {action: 'accept', at: 0},
            ]},
        {name: 'replace original and draft in one accepted edit', original: ['base', 'gap', 'tail\ud800'],
            draft: ['edited', 'gap', 'tail\udc00'], steps: [
                {action: 'edit', a: [change(0, 4, '😀\ud800x')], b: [change(11, 13, '\ud800')]},
                {action: 'accept', at: 3},
            ]},
        {name: 'custom separator affects accept and reject differently', original: ['AA', 'zz\ud800', 'keep'],
            draft: ['BB😀', 'xx\udc00', 'keep'], separator: '||', steps: [
                {action: 'accept', at: 2}, {action: 'reject', at: 2},
            ]},
        {name: 'filters can decline both kinds of updates', original: ['aa', 'bb'], draft: ['aa', 'bbX'], deny: true,
            steps: [{action: 'accept', at: 4}, {action: 'reject', at: 4}]},
    ]) {
        let accepted;
        const state = EditorState.create({doc: Text.of(draft), extensions: [
            unifiedMergeView({original: Text.of(original)}), separator ? EditorState.lineSeparator.of(separator) : [],
            deny ? EditorState.transactionFilter.of(tr => tr.isUserEvent('revert') || tr.isUserEvent('accept') ? [] : tr) : [],
        ]});
        const view = {state, dispatch(spec) { accepted = this.state.update(spec); this.state = accepted.state; }};
        let previous = getChunks(view.state).chunks;
        const initial = chunkRows(previous);
        const replay = steps.map(step => {
            accepted = null;
            let handled;
            if (step.action === 'edit') {
                const list = edits => edits.map(([from,to,insert]) => ({from,to,insert:String.fromCharCode(...insert)}));
                const original = ChangeSet.of(list(step.a), getOriginalDoc(view.state).length);
                view.dispatch({effects: originalDocChangeEffect(view.state, original), changes: list(step.b), userEvent: 'input.type'});
                handled = true;
            } else {
                handled = (step.action === 'accept' ? acceptChunk : rejectChunk)(view, step.at);
            }
            const next = getChunks(view.state).chunks;
            const retained = next.map(chunk => previous.findIndex(old => old.changes === chunk.changes));
            previous = next;
            return {...step, handled, event: accepted?.annotation(Transaction.userEvent) ?? null,
                changed: !!accepted?.docChanged, docs: docs(getOriginalDoc(view.state), view.state.doc),
                chunks: chunkRows(next), retained};
        });
        assert.deepEqual(getOriginalDoc(state).toJSON(), original);
        assert.deepEqual(state.doc.toJSON(), draft);
        console.log(JSON.stringify({name, original: original.map(units), draft: draft.map(units),
            separator: units(separator), deny, initial, steps: replay}));
    }
    for (const [name, original, draft] of [
        ['two chunks at opposite ends', ['😀\ud800', 'same', 'still', 'end'], ['a😀\udc00', 'same', 'still', 'new\ud800']],
        ['two chunks in the middle', ['top', 'prev', '', 'same', 'skip', 'later', 'tail'], ['top', 'new\udc00', '', 'same', 'skip', 'next😀', 'tail']],
        ['empty destination range', ['top', 'removed\ud800', 'same', 'skip', 'end'], ['top', 'same', 'skip', 'new😀', 'end']],
        ['one chunk at end', ['top', 'same', 'before'], ['top', 'same', 'after\ud800']],
        ['identical documents', ['😀'], ['😀']],
    ]) {
        const a = Text.of(original), b = Text.of(draft);
        const initial = EditorState.create({doc: b, extensions: unifiedMergeView({original: a})});
        const probes = [];
        for (let head = 0; head <= b.length; head++) {
            const state = initial.update({selection: {anchor: b.length, head}}).state;
            for (const [forward, command] of [[true, goToNextChunk], [false, goToPreviousChunk]]) {
                let tx;
                const handled = command({state, dispatch(result) { tx = result; }});
                const range = tx?.effects[0].value.range;
                probes.push({head, forward, handled, event: tx?.annotation(Transaction.userEvent) ?? null,
                    selected: tx?.state.selection.main.head ?? null,
                    reveal: range ? [range.anchor, range.head] : null});
            }
        }
        console.log(JSON.stringify({name, original: original.map(units), draft: draft.map(units), probes}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
