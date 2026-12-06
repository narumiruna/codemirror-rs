// node crates/state/tests/fixtures/utf16_computed_hooks.mjs <archive-root>
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-computed-hooks.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {Annotation, Compartment, EditorState, Prec, StateEffect, StateField, Text} =
        await load('@codemirror/state');
    const enable = StateEffect.define(), slot = new Compartment(), mark = Annotation.define();
    const enabled = StateField.define({
        create: () => false,
        update: (value, tr) => value || tr.effects.some(effect => effect.is(enable)),
    });
    const {changeFilter, transactionFilter, transactionExtender} = EditorState;
    const facets = [changeFilter, transactionFilter, transactionExtender];
    const hooks = [], computed = [];
    const protect = () => { hooks.push('protect'); return [1, 2]; };
    const allow = () => true;
    const filter = name => tr => {
        hooks.push(`${name}:${tr.newDoc.line(1).text.charCodeAt(1)}`);
        return tr;
    };
    const filters = ['first', 'second'].map(filter);
    const extend = name => () => {
        hooks.push(name);
        return {annotations: mark.of(name)};
    };
    const pair = extend('pair'), lone = extend('lone');
    let state = EditorState.create({
        doc: Text.of(['a😀', '\ud800\nz']),
        extensions: [enabled, [
            changeFilter.of(() => { hooks.push('fixed change'); return true; }),
            transactionFilter.of(filter('fixed filter')),
            transactionExtender.of(extend('fixed extend')),
        ], slot.of(Prec.high([
            changeFilter.from(enabled, active => {
                computed.push('change');
                return active ? protect : allow;
            }),
            transactionFilter.computeN([enabled], state => {
                computed.push('filter');
                return state.field(enabled) ? filters : [];
            }),
            transactionExtender.compute(['doc'], state => {
                computed.push('extend');
                return state.doc.line(1).length === 3 ? pair : lone;
            }),
        ]))],
    });
    computed.length = 0;
    for (const [name, spec] of [
        ['enable using starting hooks', {effects: enable.of(null)}],
        ['protect a split pair', {changes: [{from: 1, to: 2, insert: 'Q'}, {from: 7, insert: '\udfff'}]}],
        ['bypass filters and leave a lone low surrogate', {changes: {from: 1, to: 2}, filter: false}],
        ['remove computed hooks using starting hooks', {effects: slot.reconfigure([])}],
        ['edit after removal', {changes: {from: 1, to: 2}}],
    ]) {
        const tr = state.update(spec), next = tr.state;
        const changed = facets.map(facet => state.facet(facet) !== next.facet(facet));
        console.log(JSON.stringify({name, hooks: hooks.splice(0), computed: computed.splice(0).sort(),
            changed, marks: tr.annotations.filter(entry => entry.type === mark).map(entry => entry.value),
            doc: JSON.stringify(next.doc.toJSON())}));
        state = next;
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
