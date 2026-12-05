// node lint_unit_gutter.mjs <local npm archives> > lint_unit_gutter.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'lint-unit-gutter-'));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));

try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {Compartment, EditorState, Text} = await load('@codemirror/state');
    const {diagnosticCount, lintGutter, linter, setDiagnostics, setDiagnosticsEffect} = await load('@codemirror/lint');
    const lines = ['😀A\r\n', '', 'B\r', 'Q\udc00'];
    const specs = [[0, 1, 'hint'], [1, 2, 'error'], [4, 5, 'info'], [6, 6, 'warning'],
        [7, 9, 'error'], [10, 999, 'info']];
    const diagnostics = specs.map(([from, to, severity], id) => ({from, to, severity, id, message: `${id}:\ud800`}));
    const calls = [];
    const filter = (rows, state) => {
        calls.push([state.doc.length, state.selection.main.head, rows.map(d => d.id)]);
        return rows.filter(d => d.severity !== 'error').reverse();
    };
    const config = new Compartment();
    const body = new Compartment();
    const initialGutter = lintGutter();
    const [, field] = initialGutter;
    let state = EditorState.create({doc: Text.of(lines), extensions: [EditorState.lineSeparator.of('||'), config.of(initialGutter), body.of([])]});
    const rows = [];
    let last;
    function capture(name, operation) {
        const set = state.field(field);
        const gutter = [];
        for (const iter = set.iter(); iter.value; iter.next()) {
            gutter.push([iter.from, iter.to, iter.value.diagnostics.map(d => d.id), iter.value.severity]);
        }
        rows.push({name, operation, gutter, bodyCount: diagnosticCount(state), calls: calls.splice(0), same: last === set});
        last = set;
    }
    const set = [4, 0, 1, 3, 2, 5, 1];
    capture('gutter starts empty without installing body lint', {});
    state = state.update({effects: setDiagnosticsEffect.of(set.map(i => diagnostics[i]))}).state;
    capture('gutter sees direct effect without a body field', {gutterSet: set});
    state = state.update({effects: [config.reconfigure([lintGutter({markerFilter: filter}), lintGutter({markerFilter: filter})]),
        body.reconfigure(linter(null, {markerFilter: list => list.filter(d => d.severity !== 'info')}))]}).state;
    capture('configure each filter without replacing current gutter', {filters: true});
    const draft = state.update({changes: {from: 0, insert: 'Z'}, selection: {anchor: 1}, effects: setDiagnosticsEffect.of(set.map(i => diagnostics[i]))});
    state = draft.state;
    capture('filter gutter independently against result state', {gutterSet: set, change: [0, 0, units('Z')], head: 1});
    state = state.update({selection: {anchor: 2}}).state;
    capture('selection only keeps retained markers', {head: 2});
    for (const [name, from, to, insert] of [
        ['insert a stored break next to a mapped point', 6, 6, '||'],
        ['replace content LF and adjacent stored breaks', 5, 8, '\n'],
    ]) {
        state = state.update({changes: {from, to, insert}}).state;
        capture(name, {change: [from, to, units(insert)]});
    }
    const reject = config.reconfigure([lintGutter({markerFilter: filter}), lintGutter({markerFilter: rows => rows})]);
    assert.throws(() => state.update({effects: reject}).state, /Config merge conflict/);
    capture('conflicting filter leaves the snapshot unchanged', {reject: true});
    state = state.update(setDiagnostics(state, [])).state;
    capture('clear with a publication', {gutterSet: []});
    console.log(JSON.stringify({lines: lines.map(units), diagnostics: diagnostics.map(d => [d.from, d.to, d.severity, units(d.message)]), rows}));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
