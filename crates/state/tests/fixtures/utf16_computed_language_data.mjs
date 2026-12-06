// node crates/state/tests/fixtures/utf16_computed_language_data.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-computed-language-data.'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    const {Compartment, EditorState, Facet, Prec, StateEffect, StateField} = await load('@codemirror/state');
    const {languageData} = EditorState;
    const calls = [];
    const provider = id => (state, at, side) => [
        {name: `${id}:${state.doc.length}:${state.selection.main.head}:${at}:${Object.is(side, -0) ? '-0' : side}`},
        {'\ud800': id.charCodeAt(0)},
        ...(id === 'off' ? [{wordChars: ''}] : id === 'on' || id === 'legacy' ? [{wordChars: '#'}] : []),
    ];
    const enable = StateEffect.define(), slot = new Compartment();
    const enabled = StateField.define({
        create: () => false,
        update: (value, tr) => value || tr.effects.some(effect => effect.is(enable)),
    });
    const off = provider('off'), on = provider('on');
    const early = provider('doc'), late = provider('doc');
    const fixed = provider('fixed'), first = provider('first'), last = provider('last');
    const fromField = languageData.from(enabled, active => {
        calls.push('field');
        return active ? on : off;
    });
    const single = languageData.compute(['doc'], state => {
        calls.push('doc');
        return state.doc.length < 7 ? early : late;
    });
    const many = languageData.computeN(['selection'], state => {
        calls.push('selection');
        return state.selection.main.head === 2 ? [first, last] : [];
    });
    const content = () => [Prec.high(fromField), single, languageData.of(fixed), Prec.low(many)];
    const observer = Facet.define(), observe = observer.compute([languageData], state => {
        calls.push('observer');
        return state.facet(languageData).length;
    });
    let state = EditorState.create({doc: 'a😀\ud800#', extensions: [
        enabled, observe, languageData.of(provider('legacy')), slot.of(content()),
    ]});
    const append = () => ({from: state.doc.length, insert: 'x'});
    let previous;
    for (const [step, spec] of [
        ['initial', null], ['no change', () => ({})],
        ['explicit same selection', () => ({selection: {anchor: 0}})],
        ['move into pair', () => ({selection: {anchor: 2}})],
        ['same callback', () => ({changes: append()})],
        ['new callback', () => ({changes: append()})],
        ['field update', () => ({effects: enable.of(null)})],
        ['same slot content', () => ({effects: slot.reconfigure(content())})],
        ['remove', () => ({effects: slot.reconfigure([]), changes: append()})],
        ['reinstall with edit', () => ({effects: slot.reconfigure(content()), changes: append()})],
    ]) {
        if (spec) state = state.update(spec()).state;
        const providers = state.facet(languageData), word = state.wordAt(4);
        console.log(JSON.stringify({step, calls: calls.splice(0).sort(),
            same: previous ? previous === providers : null, count: state.facet(observer)[0],
            names: state.languageDataAt('name', 2, -0), units: state.languageDataAt('\ud800', 2, -0),
            word: word ? [word.from, word.to] : null}));
        previous = providers;
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
