// node crates/parity-tests/tests/fixtures/utf16_computed_policies.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'codemirror-unit-policies.'));
const units = text => Array.from({length: text.length}, (_, at) => text.charCodeAt(at));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {Compartment, EditorState, Facet, Prec, StateEffect, StateField} = await load('@codemirror/state');
    const {getIndentUnit, indentUnit} = await load('@codemirror/language');
    const {deleteCharForward} = await load('@codemirror/commands');
    const mode = StateEffect.define();
    const field = StateField.define({create: () => false, update(value, tr) {
        for (const effect of tr.effects) if (effect.is(mode)) value = effect.value;
        return value;
    }});
    const {readOnly, tabSize, lineSeparator} = EditorState;
    const policy = new Compartment(), lower = new Compartment();
    const dynamic = [readOnly.from(field), tabSize.from(field, locked => locked ? 8 : 2)];
    let calls = 0;
    const watched = Facet.define();
    const filter = [];
    let state = EditorState.create({doc: 'A😀B', selection: {anchor: 2}, extensions: [
        field, lower.of([readOnly.of(true), tabSize.of(7)]), policy.of(Prec.high(dynamic)),
        indentUnit.of('\t'), watched.compute([readOnly, tabSize], s => {
            calls++;
            return [s.readOnly, s.tabSize];
        }), EditorState.changeFilter.of(tr => {
            filter.push([tr.startState.readOnly, tr.startState.tabSize]);
            return true;
        }),
    ]});
    function record(name, spec) {
        let docChanged = false;
        if (spec) {
            const tr = state.update(spec);
            docChanged = tr.docChanged;
            state = tr.state;
        }
        const seen = filter.splice(0);
        let deletion = null;
        const handled = deleteCharForward({state, dispatch(tr) {
            deletion = tr.changes.toJSON();
        }});
        assert.equal(handled, deletion !== null);
        filter.length = 0;
        console.log(JSON.stringify({kind: 'policy', name, docChanged, seen, readOnly: state.readOnly,
            tab: state.tabSize, watched: state.facet(watched), calls, indent: getIndentUnit(state),
            doc: state.doc.toJSON().map(units), head: state.selection.main.head, deletion}));
    }
    record('create');
    record('lock', {effects: mode.of(true)});
    record('unchanged lock', {effects: mode.of(true)});
    record('direct remove low surrogate', {changes: {from: 2, to: 3}});
    record('unlock', {effects: mode.of(false)});
    record('explicit defaults', {effects: policy.reconfigure(Prec.high([readOnly.of(false), tabSize.of(4)]))});
    record('remove defaults', {effects: [lower.reconfigure([]), policy.reconfigure([])]});
    record('restore computed values', {effects: policy.reconfigure(dynamic)});

    const separator = new Compartment();
    let lines = EditorState.create({doc: 'a||b\r\nc\rd\ne', extensions: [
        lineSeparator.of('||'), separator.of(Prec.high(lineSeparator.of(''))),
    ]});
    const showLines = (name, insert) => console.log(JSON.stringify({kind: 'separator', name,
        separator: lines.facet(lineSeparator), lineBreak: units(lines.lineBreak),
        doc: lines.doc.toJSON().map(units), inserted: lines.toText(insert).toJSON().map(units)}));
    showLines('empty shadows the literal', 'f||g\r\nh');
    lines = lines.update({effects: separator.reconfigure([]), changes: {from: lines.doc.length, insert: '\r\nz||'}}).state;
    showLines('edit uses starting separator', 'f||g\r\nh');
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
