// Replay with node change_filter_empty_protection.mjs ARCHIVE_ROOT. Both archives must be local.
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from '../../../parity-tests/tests/fixtures/editor_line_offsets.mjs';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const archives = resolve(process.argv[2]);
realpathSync(join(archives, '@codemirror__state', 'state-6.7.6.tgz'));
realpathSync(join(archives, '@marijn__find-cluster-break', 'find-cluster-break-1.0.4.tgz'));
const root = mkdtempSync(join(realpathSync(tmpdir()), 'change-filter-empty-protection-'));
try {
    const {load} = pinnedModules(archives, root);
    const {EditorState, StateEffect} = await load('@codemirror/state');
    const source = 'a😀\r\nz';
    const growing = [4, 5, 'Ω!?'];
    const deleting = [0, 5, ''];
    for (const [id, edit, permissions, filter = true] of [
        ['allow', growing, [true]],
        ['empty-protection', growing, [[]]],
        ['empty-protection-no-edit', null, [true, []]],
        ['empty-result', deleting, [[], []]],
        ['bypass', growing, [[]], false],
    ]) {
        const base = projectedOffsets(source);
        const [from, to, insert] = edit ?? [0, 0, ''];
        const result = Buffer.concat([
            Buffer.from(source).subarray(0, base.byteAt(from)),
            Buffer.from(insert),
            Buffer.from(source).subarray(base.byteAt(to)),
        ]).toString();
        const {byteAt, units} = projectedOffsets(result);
        const events = [];
        const point = StateEffect.define({map([name, at], mapping) {
            const mapped = mapping.mapPos(at);
            events.push(['map', name, mapping.empty, byteAt(mapping.length),
                byteAt(mapping.newLength), byteAt(mapped)]);
            return name === 'drop' ? undefined : [name, mapped];
        }});
        const names = tr => tr.effects.map(effect => effect.value[0]);
        const state = EditorState.create({doc: source, extensions: [
            ...permissions.map((permission, i) => EditorState.changeFilter.of(() => {
                events.push(['change', i]);
                return permission;
            })),
            EditorState.transactionFilter.of(tr => {
                events.push(['transaction', names(tr)]);
                return tr;
            }),
        ]});
        const tr = state.update({changes: edit ? {from, to, insert} : undefined, filter,
            selection: {anchor: units}, effects: [point.of(['keep', units]), point.of(['drop', units])]});
        assert.equal(projectInput(source, tr), result);
        console.log(JSON.stringify({id, source, edit: edit && [base.byteAt(from), base.byteAt(to), insert],
            permissions, filter, result, head: byteAt(tr.newSelection.main.head), effects: names(tr), events}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
