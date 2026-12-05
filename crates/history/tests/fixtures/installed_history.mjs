// node crates/history/tests/fixtures/installed_history.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'installed-history.'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), scratch);
    assert.equal(pins.get('@codemirror/commands').version, '6.11.2');
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    const {Annotation, EditorState, Facet, StateEffect, StateField, Transaction} = await load('@codemirror/state');
    const {canRedoSelection, canUndoSelection, history, historyField, invertedEffects, isolateHistory,
        redo, redoDepth, redoSelection, undo, undoDepth, undoSelection} = await load('@codemirror/commands');
    const at = t => Transaction.time.of(t);
    const emit = value => console.log(JSON.stringify(value));
    const units = s => Array.from({length: s.doc.length}, (_, i) => s.doc.toString().charCodeAt(i));
    const depths = s => [undoDepth(s), redoDepth(s)];
    const change = (s, from, to, insert, t) => s.update({changes: {from, to, insert}, annotations: at(t)}).state;
    const dispatch = (s, cmd) => {
        let tr;
        assert.equal(cmd({state: s, dispatch: t => {tr = t;}}), true);
        return tr;
    };
    {
        let fieldCalls = 0, inverterCalls = 0;
        const reader = StateField.define({create: () => 0, update: (_, t) => {
            fieldCalls++;
            return undoDepth(t.state);
        }});
        const depth = Facet.define({combine: xs => xs[0] ?? 0});
        const seen = [];
        const read = tr => seen.push([tr.state, tr.state.field(reader), tr.state.facet(depth)]);
        const start = EditorState.create({doc: '\ud800', extensions: [reader, depth.from(reader), history(),
            invertedEffects.of(() => {inverterCalls++; return [];}),
            EditorState.transactionFilter.of(tr => {read(tr); return tr;}),
            EditorState.transactionExtender.of(tr => {read(tr); return null;})]});
        const tr = start.update({changes: {from: 1, insert: '\udc00'}, annotations: at(500)});
        emit({case: 'dependent-before-history', depths: [undoDepth(start), undoDepth(tr.state)],
            seen: seen.map(([s, d, f]) => [s === tr.state, d, f]), fieldCalls, inverterCalls});
    }
    {
        const trace = [];
        let discarded;
        const s = EditorState.create({extensions: [history(),
            invertedEffects.of(tr => {trace.push(tr.state.doc.toString()); return [];}),
            EditorState.transactionFilter.of(tr => {
                discarded = tr.state;
                return {changes: {from: 0, insert: 'y'}, annotations: at(510)};
            })]});
        const tr = s.update({changes: {from: 0, insert: 'x'}, annotations: at(500)});
        const accepted = tr.state;
        emit({case: 'replacement-candidate', trace, depths: [undoDepth(discarded), undoDepth(accepted)],
            same: discarded === accepted});
    }
    {
        const trace = [], flip = StateEffect.define();
        const invert = name => invertedEffects.of(tr => {
            trace.push(`${name}:${tr.state.doc}:${tr.effects.some(e => e.is(flip))}`);
            return [flip.of(null)];
        });
        const start = EditorState.create({extensions: invert('old')});
        const end = start.update({changes: {from: 0, insert: 'a'},
            effects: StateEffect.reconfigure.of([history(), invert('new')]), annotations: at(500)}).state;
        const replay = dispatch(end, undo);
        const removed = end.update({changes: {from: 1, insert: 'b'}, effects: StateEffect.reconfigure.of([])}).state;
        emit({case: 'install-remove-start-inverter', trace, depths: [undoDepth(end), redoDepth(replay.state)],
            removed: removed.field(historyField, false) === undefined});
    }
    for (const mode of ['retain', 'drop', 'fallback']) {
        const trace = [], extra = Annotation.define();
        const s = EditorState.create({extensions: [history(), EditorState.transactionFilter.of(tr => {
            if (!tr.isUserEvent('select.undo')) return tr;
            trace.push('filter');
            if (mode === 'retain') return {changes: {from: 0, to: 1, insert: 'a'}, annotations: tr.annotations};
            return {selection: tr.selection, annotations: at(800)};
        }), EditorState.transactionExtender.of(tr => {
            if (tr.isUserEvent('undo') || tr.isUserEvent('select.undo')) {
                trace.push('extender');
                return {annotations: extra.of('extra')};
            }
            return null;
        })]});
        const edited = change(s, 0, 0, 'a', 500);
        const selected = mode === 'fallback' ? edited : edited.update({selection: {anchor: 1}, annotations: at(750)}).state;
        const tr = dispatch(selected, undoSelection);
        emit({case: `selection-replay-${mode}`, trace, actual: [...depths(tr.state), canUndoSelection(tr.state),
            tr.scrollIntoView, tr.annotation(extra) ?? null], doc: units(tr.state), head: tr.state.selection.main.head,
            changed: tr.docChanged, extras: tr.annotations.filter(a => a.type === extra).length});
    }
    {
        let s = EditorState.create({doc: 'abc', extensions: history()});
        s = s.update({selection: {anchor: 1}, userEvent: 'select.pointer', annotations: at(500)}).state;
        s = s.update({selection: {anchor: 2}, userEvent: 'select.pointer', annotations: at(501)}).state;
        const steps = [undoSelection, redoSelection, undoSelection].map(cmd => {
            s = dispatch(s, cmd).state;
            return [s.selection.main.head, ...depths(s), canUndoSelection(s), canRedoSelection(s)];
        });
        emit({case: 'selection-groups', steps});
    }
    {
        let s = EditorState.create({extensions: history()});
        const observations = [];
        for (const [from, insert, time, userEvent, isolation] of [
            [0, 'a', 500, 'input.type'], [1, 'b', 501, 'input.type'],
            [2, 'c', 1001, 'input.type'], [3, 'd', 1002, 'input.type', 'full'],
            [4, 'e', 2000, 'input.type.compose'],
        ]) {
            s = s.update({changes: {from, insert}, userEvent,
                annotations: [at(time), ...(isolation ? [isolateHistory.of(isolation)] : [])]}).state;
            observations.push(undoDepth(s));
        }
        const replay = [undo, undo, undo, redo, redo, redo].map(cmd => {
            s = dispatch(s, cmd).state;
            return [s.doc.toString(), ...depths(s)];
        });
        emit({case: 'stock-grouping', observations, replay});
    }
    {
        let s = change(EditorState.create({extensions: history()}), 0, 0, 'a', 500);
        const effect = StateEffect.define();
        const steps = [
            {scrollIntoView: true}, {effects: effect.of(null)},
            {annotations: Transaction.addToHistory.of(false)},
            {annotations: isolateHistory.of('before')},
            {annotations: isolateHistory.of('before')},
        ].map(spec => {
            const next = s.update(spec).state;
            const same = next.field(historyField) === s.field(historyField);
            s = next;
            return [same, ...depths(s)];
        });
        emit({case: 'retained-field-identity', steps});
    }
    {
        const start = EditorState.create({doc: '\ud800\n\udc00', selection: {anchor: 1}, extensions: history()});
        const a = change(start, 0, 1, 'x', 500);
        const b = change(a, 0, 0, 'y', 1100);
        const remote = b.update({changes: {from: 2, insert: '!'}, annotations: [at(1200), Transaction.addToHistory.of(false)]}).state;
        const undone = dispatch(remote, undo).state, fields = {history: historyField};
        const restored = EditorState.fromJSON(undone.toJSON(fields), {extensions: history()}, fields);
        emit({case: 'mapped-wire', wire: restored.toJSON(fields).history,
            undo: units(dispatch(restored, undo).state), redo: units(dispatch(restored, redo).state)});
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
