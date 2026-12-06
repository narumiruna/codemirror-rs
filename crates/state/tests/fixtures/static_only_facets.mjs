// node crates/state/tests/fixtures/static_only_facets.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-static-only-facets.'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    const pin = pins.get('@codemirror/state');
    assert.equal(pin.version, '6.7.6');
    const {Compartment, EditorState, Facet, Prec, StateField} = await load(pin.name);
    const field = StateField.define({create: () => 7, update: value => value});
    const observer = Facet.define();
    const fixed = Facet.define({
        static: true,
        combine: values => values.reduce((combined, input) => combined * 10 + input, 0),
        enables: reader => observer.compute([reader], state => state.facet(reader)),
    });
    const list = Facet.define({static: true});
    const dynamic = Facet.define();
    const never = () => { throw new Error('unexpected callback'); };
    function attempt(build) {
        try {
            build();
            return null;
        } catch (error) {
            assert.equal(error.constructor, Error);
            return error.message;
        }
    }
    const rejections = [fixed, list].map(facet => ({
        compute: attempt(() => facet.compute([], never)),
        computeN: attempt(() => facet.computeN([], never)),
        from: attempt(() => facet.from(field, never)),
    }));
    console.log(JSON.stringify({version: pin.version, integrity: pin.integrity, rejections}));

    const slot = new Compartment();
    const content = (low, high) => [fixed.of(low), list.of(low), Prec.high([fixed.of(high), list.of(high)])];
    let state = EditorState.create({doc: 'x', extensions: [
        field, slot.of(content(1, 2)),
        dynamic.compute(['doc'], state => state.doc.length),
        dynamic.computeN(['doc'], state => [10 + state.doc.length, 20 + state.doc.length]),
        dynamic.from(field, value => value),
    ]});
    for (const [step, spec] of [
        ['initial', null],
        ['edit', {changes: {from: 1, insert: 'y'}}],
        ['replace', {effects: slot.reconfigure(content(3, 4))}],
        ['remove', {effects: slot.reconfigure([])}],
    ]) {
        if (spec) state = state.update(spec).state;
        console.log(JSON.stringify({step, fixed: state.facet(fixed), list: state.facet(list),
            observer: state.facet(observer), dynamic: state.facet(dynamic)}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
