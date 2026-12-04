// node lint_unit_ranges.mjs <local npm archives> > lint_unit_ranges.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'lint-unit-ranges-'));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));

try {
    const {pins, load} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        const archive = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(archive), `missing offline archive: ${archive}`);
    }
    const {Compartment, EditorState, Prec, StateEffect, Text} = await load('@codemirror/state');
    const {EditorView} = await load('@codemirror/view');
    const {closeLintPanel, diagnosticCount, forEachDiagnostic, linter, nextDiagnostic, openLintPanel, previousDiagnostic, setDiagnostics, setDiagnosticsEffect} = await load('@codemirror/lint');
    const severity = ['hint', 'info', 'warning', 'error'];
    const diagnostic = ([from, to, id, sev]) => ({
        from, to, id, message: `${id}:\ud800`, severity: severity[sev],
        source: id % 2 ? 'file:\udc00' : undefined,
        markClass: id % 2 ? `m-${id}:\ud800` : id === 2 ? '' : undefined,
    });
    const setup = ['😀A\r\nB', '', '', 'C\udc00'];
    let state = EditorState.create({doc: Text.of(setup), extensions: EditorState.lineSeparator.of('||')});
    const before = state;
    const d = [
        [0, 6, 1, 2], [1, 4, 2, 3], [1, 1, 3, 1], [2, 2, 4, 0],
        [6, 9, 5, 3], [9, 999, 6, 2], [999, 999, 7, 1], [4, 5, 8, 1],
    ].map(diagnostic);
    const snapshots = [];
    const capture = (name, operation, source) => {
        const located = [];
        forEachDiagnostic(source, (d, from, to) => located.push([d.id, from, to, d.from, d.to, units(d.message), d.source === undefined ? null : units(d.source)]));
        const markers = readMarkers(source);
        assert.equal(diagnosticCount(source), markers.length);
        const queries = Array.from({length: source.doc.length + 1}, (_, at) => [at, at]);
        if (source.doc.length > 2) queries.push([2, 1]);
        const navigation = queries.map(([anchor, head]) => {
            const state = source.update({selection: {anchor, head}}).state;
            const moves = [nextDiagnostic, previousDiagnostic].map(command => {
                let result = null;
                const handled = command({state, plugin() { return null; }, dispatch(spec) {
                    const tr = state.update(spec);
                    assert.equal(tr.docChanged, false);
                    result = [tr.newSelection.main.anchor, tr.newSelection.main.head, tr.scrollIntoView];
                }});
                assert.equal(handled, result !== null);
                return result;
            });
            return [anchor, head, moves];
        });
        snapshots.push({name, operation, count: diagnosticCount(source), located, markers, navigation});
    };
    const readMarkers = source => {
        const markers = [];
        for (const set of source.facet(EditorView.decorations)) {
            if (typeof set === 'function') continue;
            for (const it = set.iter(); it.value; it.next()) {
                const spec = it.value.spec;
                const level = spec.widget ? spec.widget.sev : spec.class.split(' ')[1].slice('cm-lintRange-'.length);
                const cls = spec.widget ? `cm-lintPoint cm-lintPoint-${level}` : spec.class;
                markers.push([it.from, it.to, Boolean(spec.widget), Boolean(spec.inclusiveEnd), spec.diagnostics.map(d => d.id), level, units(cls)]);
            }
        }
        return markers;
    };
    capture('uninstalled', {}, state);
    const set = [0, 1, 2, 3, 4, 5, 6, 7, 1];
    state = state.update(setDiagnostics(state, set.map(i => d[i]))).state;
    const retained = state;
    capture('set overlaps, split points and clip EOF', {set}, state);
    for (const [name, changes] of [
        ['insert inside surrogate', [[1, 1, 'x']]],
        ['delete across split point', [[1, 4, '']]],
        ['insertion at continued edge', [[3, 3, '!!']]],
        ['extend original EOF', [[11, 11, 'Z']]],
    ]) {
        const edit = changes.map(([from, to, insert]) => ({from, to, insert}));
        state = state.update({changes: edit}).state;
        capture(name, {changes: changes.map(([from, to, insert]) => [from, to, units(insert)])}, state);
    }
    const replacements = [d[4], d[5]];
    const change = {from: 0, to: 0, insert: 'Q'};
    state = state.update({...setDiagnostics(state, replacements), changes: change}).state;
    capture('replace using result coordinates', {set: [4, 5], changes: [[0, 0, units('Q')]]}, state);
    state = state.update(setDiagnostics(state, [])).state;
    capture('clear', {set: []}, state);
    capture('retained marks', {retained: true}, retained);
    capture('retained uninstalled state', {uninstalled: true}, before);
    const calls = [];
    const comp = new Compartment();
    const first = linter(null, {markerFilter(list, s) {
        calls.push(['first', s.doc.length, s.selection.main.head, s.readOnly, list.map(d => d.id)]);
        return list.filter(d => d.severity !== 'error').reverse();
    }});
    const extra = d[3];
    const second = linter(null, {markerFilter(list, s) {
        calls.push(['second', s.doc.length, s.selection.main.head, s.readOnly, list.map(d => d.id)]);
        return [extra, ...list];
    }});
    let filtered = EditorState.create({doc: Text.of(setup), extensions: [EditorState.lineSeparator.of('||'), comp.of([])]});
    filtered = filtered.update({changes: {from: 1, insert: 'z'}, selection: {anchor: 2}, effects: [
        comp.reconfigure([second, Prec.high(first), EditorState.readOnly.of(true)]),
        setDiagnosticsEffect.of([d[1], d[0]]),
        setDiagnosticsEffect.of([d[2], d[1], d[6], d[0]]),
    ]}).state;
    const withFilters = readMarkers(filtered);
    filtered = filtered.update({effects: comp.reconfigure(linter(null))}).state;
    const noFilterReconfigure = readMarkers(filtered);
    filtered = filtered.update({effects: setDiagnosticsEffect.of([d[1]])}).state;
    const noFilterRepublish = readMarkers(filtered);
    const [, append] = setDiagnostics(EditorState.create(), []).effects;
    assert(append.is(StateEffect.appendConfig));
    const [field] = append.value;
    const panelComp = new Compartment();
    const panels = [];
    let panel = EditorState.create({doc: Text.of(setup), extensions: [EditorState.lineSeparator.of('||'), panelComp.of([])]});
    let previousPanel;
    const panelStep = (name, operation = {}) => {
        let dispatches = 0;
        const view = {state: panel, plugin() { return null; }, dispatch(spec) {
            panel = panel.update(spec).state;
            dispatches++;
        }};
        if (operation.open) openLintPanel(view);
        else if (operation.close) assert.equal(closeLintPanel(view), dispatches > 0);
        else if (operation.config) {
            const filters = operation.config === 'filter-all' ? {markerFilter: () => []} : {};
            view.dispatch({effects: panelComp.reconfigure([linter(null, {autoPanel: false}), linter(null, {autoPanel: true, ...filters})])});
        } else if (operation.set) view.dispatch(setDiagnostics(panel, operation.set.map(index => d[index])));
        else if (operation.selection) view.dispatch({selection: {anchor: operation.selection[0], head: operation.selection[1]}});
        else if (operation.edit) view.dispatch({changes: {from: operation.edit[0], to: operation.edit[1], insert: operation.edit[2]}});
        const data = panel.field(field, false);
        const selected = data?.panel && data.selected;
        panels.push({name, operation, dispatches, panel: Boolean(data?.panel), same: data === previousPanel,
            selected: selected ? [selected.diagnostic.id, selected.from, selected.to] : null, count: diagnosticCount(panel)});
        previousPanel = data;
    };
    panelStep('uninstalled');
    panelStep('open lazy panel', {open: true});
    panelStep('refocus without a transaction', {open: true});
    panelStep('manual panel publication', {set: [0, 1, 4]});
    panelStep('editor selection does not alter panel row', {selection: [4, 2]});
    panelStep('manual close clears no marks', {close: true});
    panelStep('closing a closed panel is unhandled', {close: true});
    panelStep('enable optional automatic panel', {config: 'auto'});
    panelStep('automatically open for point followed by span', {set: [3, 4]});
    panelStep('deleting selected point looks for a later row', {edit: [1, 4, '']});
    panelStep('removing all remaining marks closes the panel', {edit: [0, panel.doc.length, '']});
    panelStep('filter all markers but preserve raw publication count', {config: 'filter-all'});
    panelStep('nonempty publication opens even when markers are filtered', {set: [0]});
    panelStep('edit does not close already empty markers', {edit: [0, 0, '👍']});
    panelStep('empty publication closes automatically', {set: []});
    console.log(JSON.stringify({
        lines: setup.map(units),
        diagnostics: d.map(d => [d.from, d.to, d.id, d.severity, units(d.message), d.source === undefined ? null : units(d.source), d.markClass === undefined ? null : units(d.markClass)]),
        snapshots, filtered: {calls, withFilters, noFilterReconfigure, noFilterRepublish}, panels,
    }));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
