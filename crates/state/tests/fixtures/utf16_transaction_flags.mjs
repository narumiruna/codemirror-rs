// node crates/state/tests/fixtures/utf16_transaction_flags.mjs <archive-root>
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-unit-transaction-flags.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {ChangeSet, EditorState, Text, Transaction} = await load('@codemirror/state');
    const state = EditorState.create({doc: Text.of(['\ud800zxy'])});
    const probes = ['', 'input', 'input.', 'input.type', 'input.type.compose', 'input.t', 'inputer', 'select', '.foo', '🧪', '🧪.insert'];
    for (const [name, wire, annotations, userEvent] of [
        ['canonical identity without an event', [4], [], null],
        ['split unchanged sections still report a change', [1, 3], [], 'select'],
        ['explicit zero-length replacement still reports a change', [[0], 4], [], 'input.type'],
        ['same-text replacement keeps change geometry', [[1, '\ud800'], 3], [], 'input.type.compose'],
        ['explicit empty event hides later annotations', [4], ['', 'select'], null],
        ['empty spec event adds no annotation', [4], ['input'], ''],
        ['explicit event takes priority over spec', [4], ['input.type'], 'select'],
        ['first annotation decides the event', [4], ['inputer', 'input'], null],
        ['dot boundary can follow an empty prefix', [4], ['.foo'], null],
        ['supplementary event prefix', [4], [], '🧪.insert'],
        ['stored break edit can combine with an event', [[1, '', ''], 3], [], 'input.type'],
    ]) {
        const tr = state.update({changes: ChangeSet.fromJSON(wire), userEvent: userEvent ?? undefined,
            annotations: annotations.map(event => Transaction.userEvent.of(event))});
        console.log(JSON.stringify({name, wire: JSON.stringify(wire), annotations, userEvent, probes,
            hits: probes.map(probe => tr.isUserEvent(probe)), docChanged: tr.docChanged, equal: tr.newDoc.eq(state.doc)}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
