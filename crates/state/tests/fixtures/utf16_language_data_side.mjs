// node crates/state/tests/fixtures/utf16_language_data_side.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-unit-language-data-side.'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    const {Compartment, EditorState, Prec, StateEffect, StateField} = await load('@codemirror/state');
    const unitKey = '\ud800';
    const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
    let calls = [];
    const provider = id => EditorState.languageData.of((state, at, side) => {
        calls.push([id, at, Object.is(side, -0) ? '-0' : String(side), state.doc.length, state.selection.main.head]);
        const records = [{name: id}, {[unitKey]: id + '\udc00'}];
        if (side === 0) records.push({name: id + ':neutral', [unitKey]: '\udfff'});
        records.push({name: id + ':last'});
        return records;
    });
    const slot = new Compartment();
    const observer = StateField.define({
        create: () => null,
        // Offset 6 is past the start document, but at the end of the result.
        update: (_, tr) => [tr.startState.languageDataAt('name', 6, 0), tr.state.languageDataAt('name', 6, -0)],
    });
    function report(phase, state, probes) {
        calls = [];
        const queries = probes.map(([at, side]) => {
            const numeric = side === 'default' ? undefined : Number(side);
            return {at, side, names: state.languageDataAt('name', at, numeric),
                unitValues: state.languageDataAt(unitKey, at, numeric).map(units)};
        });
        console.log(JSON.stringify({phase, queries, calls}));
    }

    // Offset 2 splits the pair. The document also contains a lone surrogate.
    const before = EditorState.create({doc: 'a😀\ud800z', selection: {anchor: 2}, extensions: [
        provider('fallback'), observer, slot.of(Prec.high(provider('initial'))),
    ]});
    report('initial', before, [[0, '0'], ...['default', '-1', '1', '-0', '0', '-2.25', '0.25',
        '-Infinity', 'Infinity', 'NaN'].map(side => [2, side]), [5, '0'], [6, '-0'], [0xffffffff, 'default']]);
    calls = [];
    const after = before.update({changes: {from: 5, insert: '!'}, selection: {anchor: 3}, effects: [
        slot.reconfigure(Prec.high(provider('changed'))), StateEffect.appendConfig.of(Prec.low(provider('appended'))),
    ]}).state;
    console.log(JSON.stringify({phase: 'field update', observed: after.field(observer), calls}));
    report('changed', after, [[2, '0'], [2, '-0'], [6, '0'], [7, '0.25']]);
    report('retained', before, [[2, '0'], [2, '-0'], [6, '0']]);

    // JavaScript positions with no exact usize representation. Keep these
    // out of the Rust replay; strict equality checks NaN and the sign of zero.
    for (const at of [-1, 5.25, -0, -Infinity, Infinity, NaN, Number.MAX_VALUE]) {
        calls = [];
        assert.deepEqual(before.languageDataAt('name', at), ['initial', 'initial:last', 'fallback', 'fallback:last']);
        assert.deepEqual(calls, [['initial', at, '-1', 5, 2], ['fallback', at, '-1', 5, 2]]);
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
