// node crates/history/tests/fixtures/history_unit_dispatch.mjs [archive-root]
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-unit-history-dispatch.'));
try {
  const {load} = pinnedModules(resolve(process.argv[2] ?? root), root);
  const {Annotation, ChangeSet, EditorSelection, EditorState, MapMode, StateEffect, Text, Transaction} = await load('@codemirror/state');
  const {history, historyField, invertedEffects, isolateHistory, redo, redoDepth, redoSelection,
    undo, undoDepth, undoSelection} = await load('@codemirror/commands');
  const ops = {undo, redo, undoSelection, redoSelection};
  const wire = value => JSON.stringify(value.toJSON());
  const doc = Text.of(['a😀b', '\udc00z']);
  const initial = EditorSelection.single(1);
  for (const [name, steps] of [
    ['map and drop an effect-only event', [
      {effects: [[2, 1]], time: 100}, 'undo', 'redo',
      {changes: [[0, 0, '\ud800']], time: 120, unrecorded: true}, 'undo', 'redo',
      {changes: [[2, 4, '']], time: 130, unrecorded: true}, 'undo',
    ]],
    ['map inverse effects in a joined group', [
      {changes: [[2, 2, 'X']], effects: [[1, 1]], selection: 3, time: 100, event: 'input.type'},
      {changes: [[3, 3, '\udc00']], effects: [[4, 3]], selection: 4, time: 110, event: 'input.type'},
      {changes: [[0, 0, '\ud800']], time: 120, unrecorded: true}, 'undo', 'redo',
    ]],
    ['group through an inverse that restores a lone unit', [
      {changes: [[1, 2, 'H']], effects: [[0, 1]], selection: 2, time: 100, event: 'input.type'},
      {changes: [[1, 2, 'J']], effects: [[3, 2]], selection: 2, time: 110, event: 'input.type'},
      'undo', 'redo',
    ]],
    ['invert only accepted changes and keep isolation', [
      {changes: [[0, 0, 'Q'], [1, 3, 'X'], [3, 3, '\ud800']], effects: [[2, 3], [6, 1]],
        selection: 5, event: 'input.protected', time: 100},
      {changes: [[1, 1, 'Z']], event: 'input.type', time: 550, isolate: 'before'},
      'undo', 'undo', 'redo', 'redo',
    ]],
    ['selection replay becomes a same-text edit', [
      {selection: 4, event: 'select.pointer', time: 100}, 'undoSelection', 'redo', 'undo',
    ]],
    ['fresh selection-filter specs omit the replay marker', [
      {selection: 5, event: 'select.pointer', time: 100}, 'undoSelection', 'undo', 'redo',
    ]],
    ['wire drops runtime effects without losing the event', [
      {effects: [[2, 1]], time: 100}, 'restore', 'undo', 'redoSelection',
    ]],
    ['read-only edit replay', [
      {changes: [[2, 2, 'Q']], time: 100}, 'undo', 'undoSelection', 'redo', 'redoSelection',
    ]],
  ]) {
    const calls = [];
    const tag = Annotation.define();
    const point = StateEffect.define({map(value, desc) {
      const [at, delta] = value;
      const mapped = desc.mapPos(at, -1, MapMode.TrackDel);
      calls.push(['map', at, delta, desc.length, desc.newLength, mapped,
        desc instanceof ChangeSet ? wire(desc) : null]);
      return mapped == null ? undefined : [mapped, delta];
    }});
    const event = tr => tr.annotation(Transaction.userEvent) ?? null;
    const points = tr => tr.effects.filter(x => x.is(point)).map(x => x.value);
    const extensions = [history(),
      EditorState.changeFilter.of(tr => {
        calls.push(['change filter', event(tr), wire(tr.changes)]);
        return event(tr) === 'input.protected' ? [1, 3] : true;
      }),
      EditorState.transactionFilter.of(tr => {
        calls.push(['transaction filter', event(tr), wire(tr.changes)]);
        if (event(tr) !== 'select.undo') return tr;
        if (name === 'selection replay becomes a same-text edit') {
          const changes = ChangeSet.of({from: 0, to: 1, insert: 'a'}, tr.startState.doc.length);
          return Transaction.create(tr.startState, changes, tr.selection, tr.effects, tr.annotations, tr.scrollIntoView);
        }
        if (name === 'fresh selection-filter specs omit the replay marker') {
          return {changes: {from: 1, to: 2, insert: '\ud800'}, annotations: Transaction.time.of(107), userEvent: 'input.other'};
        }
        return tr;
      }),
      EditorState.transactionExtender.of(tr => {
        calls.push(['extender', event(tr), wire(tr.changes), points(tr)]);
        return {annotations: tag.of('extended')};
      }),
      invertedEffects.of(tr => {
        calls.push(['invert first', event(tr), wire(tr.changes), wire(tr.startState.doc), wire(tr.newDoc), points(tr)]);
        return points(tr).map(([at, delta]) => point.of([at, -delta]));
      }),
      invertedEffects.of(tr => {
        calls.push(['invert second', event(tr)]);
        return [];
      }),
    ];
    const readOnly = name === 'read-only edit replay';
    if (readOnly) extensions.push(EditorState.readOnly.of(true));
    let state = EditorState.create({doc, selection: initial, extensions});
    const historyWire = () => JSON.stringify(state.toJSON({history: historyField}).history);
    const output = [];
    for (const step of steps) {
      calls.length = 0;
      let input = step, tr;
      if (step === 'restore') {
        const json = state.toJSON({history: historyField});
        state = EditorState.fromJSON(json, {extensions}, {history: historyField});
      } else if (typeof step === 'string') {
        const handled = ops[step]({state, dispatch(transaction) { tr = transaction; }});
        assert.equal(handled, tr != null, `${name}: ${step}`);
      } else {
        const changes = ChangeSet.of((step.changes ?? []).map(([from, to, insert]) => ({from, to, insert})), state.doc.length);
        input = {...step, changes: wire(changes)};
        const annotations = [Transaction.time.of(step.time)];
        if (step.unrecorded) annotations.push(Transaction.addToHistory.of(false));
        if (step.isolate) annotations.push(isolateHistory.of(step.isolate));
        tr = state.update({changes, selection: step.selection == null ? undefined : EditorSelection.single(step.selection),
          effects: (step.effects ?? []).map(value => point.of(value)), annotations, userEvent: step.event});
      }
      const accepted = tr ? {
        changes: wire(tr.changes), inverse: wire(tr.changes.invert(state.doc)), event: event(tr),
        points: points(tr), scroll: tr.scrollIntoView, tag: tr.annotation(tag),
      } : null;
      if (tr) state = tr.state;
      output.push({input, accepted, calls: calls.slice(), doc: wire(state.doc), selection: wire(state.selection),
        depths: [undoDepth(state), redoDepth(state)], history: historyWire()});
    }
    console.log(JSON.stringify({name, readOnly, doc: wire(doc), initial: wire(initial), steps: output}));
  }
} finally {
  rmSync(root, {recursive: true, force: true});
}
