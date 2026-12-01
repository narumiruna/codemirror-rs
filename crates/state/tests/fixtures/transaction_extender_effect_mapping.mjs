// Replay with node transaction_extender_effect_mapping.mjs ARCHIVE_ROOT.
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from '../../../parity-tests/tests/fixtures/editor_line_offsets.mjs';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const archives = resolve(process.argv[2]);
realpathSync(join(archives, '@codemirror__state', 'state-6.7.6.tgz'));
realpathSync(join(archives, '@marijn__find-cluster-break', 'find-cluster-break-1.0.4.tgz'));
const root = mkdtempSync(join(realpathSync(tmpdir()), 'transaction-extender-effect-mapping-'));
try {
    const {pins, load} = pinnedModules(archives, root);
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    assert.equal(pins.get('@marijn/find-cluster-break').version, '1.0.4');
    const {Annotation, EditorState, StateEffect, Transaction} = await load('@codemirror/state');
    for (const [id, source, edit, input, extenders, filter] of [
        ['metadata-only', 'a😀\r\nz', [4, 5, 'Ω!?'], ['base', 'drop'], ['scroll', 'skip', 'annotation'], true],
        ['stacked-effects', 'abc', [1, 2, 'XYZ'], ['base'], ['outer', 'annotation', 'inner'], false],
        ['empty-result', '😀', [0, 2, ''], ['base'], ['skip', 'inner'], true],
        ['no-additions', 'abcd', [1, 2, 'Z'], ['drop'], ['skip'], true],
    ]) {
        const [from, to, insert] = edit;
        const base = projectedOffsets(source);
        const result = Buffer.concat([
            Buffer.from(source).subarray(0, base.byteAt(from)),
            Buffer.from(insert),
            Buffer.from(source).subarray(base.byteAt(to)),
        ]).toString();
        const {byteAt, units} = projectedOffsets(result);
        const events = [];
        const annotation = Annotation.define();
        const effect = StateEffect.define({map({name, at, passes}, mapping) {
            const mapped = mapping.mapPos(at);
            events.push(['map', name, passes, mapping.empty, byteAt(mapping.length),
                byteAt(mapping.newLength), byteAt(mapped)]);
            return name === 'drop' ? undefined : {name, at: mapped, passes: passes + 1};
        }});
        const makeEffect = name => effect.of({name, at: units, passes: 0});
        const effects = tr => tr.effects.map(({value: {name, at, passes}}) => [name, byteAt(at), passes]);
        const annotations = tr => tr.annotations.filter(item => item.type === annotation).map(item => item.value);
        const state = EditorState.create({doc: source, extensions: extenders.map(name =>
            EditorState.transactionExtender.of(tr => {
                events.push(['extend', name, effects(tr), annotations(tr), tr.scrollIntoView]);
                if (name === 'skip') return {};
                if (name === 'scroll') return {scrollIntoView: true};
                if (name === 'annotation') return {annotations: annotation.of(name)};
                return {effects: makeEffect(name)};
            }))});
        const tr = state.update({changes: {from, to, insert}, selection: {anchor: units},
            effects: input.map(makeEffect), annotations: [annotation.of('base'), Transaction.time.of(42)], filter});
        assert.equal(projectInput(source, tr), result);
        console.log(JSON.stringify({id, source, edit: [base.byteAt(from), base.byteAt(to), insert], input,
            extenders, filter, result, head: byteAt(tr.newSelection.main.head), time: tr.annotation(Transaction.time),
            effects: effects(tr), annotations: annotations(tr), scroll: tr.scrollIntoView, events}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
