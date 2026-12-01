// Replay with node state_json_selection_policy.mjs ARCHIVE_ROOT.
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from '../../../parity-tests/tests/fixtures/editor_line_offsets.mjs';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const archives = resolve(process.argv[2]);
realpathSync(join(archives, '@codemirror__state', 'state-6.7.6.tgz'));
realpathSync(join(archives, '@marijn__find-cluster-break', 'find-cluster-break-1.0.4.tgz'));
const root = mkdtempSync(join(realpathSync(tmpdir()), 'state-json-selection-policy-'));
try {
    const {load} = pinnedModules(archives, root);
    const {EditorState, Prec, StateField} = await load('@codemirror/state');
    const doc = 'a😀\r\néz';
    const {byteAt} = projectedOffsets(doc);
    const project = ({ranges, main}) => ({ranges: ranges.map(({anchor, head}) => ({
        anchor: byteAt(anchor), head: byteAt(head),
    })), main});
    const input = {ranges: [{anchor: 1, head: 1}, {anchor: 5, head: 4}], main: 1};
    for (const [id, policy, serialized] of [
        ['single-decoder', [false], true],
        ['single-initializer', [false], false],
        ['any-true', [false, true], true],
    ]) {
        const snapshot = state => project(state.selection.toJSON());
        const field = StateField.define({
            create: state => ({source: 'create', selection: snapshot(state)}),
            fromJSON: (source, state) => ({source, selection: snapshot(state)}),
            update: previous => previous,
        });
        const providers = policy.map(value => EditorState.allowMultipleSelections.of(value));
        providers[0] = Prec.highest(providers[0]);
        const wire = {doc, selection: input, ...(serialized ? {field: 'decode'} : {})};
        const state = EditorState.fromJSON(wire, {extensions: [...providers, field]}, {field});
        assert.equal(state.doc.toString(), doc.replace('\r\n', '\n'));
        console.log(JSON.stringify({id, policy, wire: {...wire, selection: project(input)},
            selection: snapshot(state), field: state.field(field),
            nextSelection: snapshot(state.update({}).state)}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
