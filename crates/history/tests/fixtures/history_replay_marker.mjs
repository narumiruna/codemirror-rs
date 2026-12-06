// node crates/history/tests/fixtures/history_replay_marker.mjs /tmp/java-assigned-pins.10yGCH
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'cmr-history-replay-marker.'));
try {
  assert.ok(process.argv[2], 'pass the offline archive root');
  const {pins, load} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
  assert.equal(pins.get('@codemirror/commands').version, '6.11.2');
  assert.equal(pins.get('@codemirror/state').version, '6.7.6');
  const {EditorState, StateEffect, Transaction} = await load('@codemirror/state');
  const {history, historyField, undo, redo, undoSelection, redoSelection, undoDepth, redoDepth,
    canUndoSelection, canRedoSelection, invertedEffects} = await load('@codemirror/commands');
  const commands = {undo, redo, undoSelection, redoSelection};
  const event = tr => tr.annotation(Transaction.userEvent) ?? null;
  const stamp = (tr, name) => name === 'input.replaced' ? tr.annotation(Transaction.time) : null;
  const doc = 'a😀b';
  const ops = ['undoSelection', {insert: '!', time: 800}, {head: 1, time: 1000},
    {head: 3, time: 1100}, 'undo', 'undoSelection', {head: 4, time: 1499}, {head: 5, time: 1500},
    'undoSelection', 'undoSelection', 'redoSelection', 'redoSelection',
    'undoSelection', 'undoSelection', 'undoSelection', 'redo', 'redoSelection'];

  for (const drop of [true, false]) {
    const calls = [];
    const mark = StateEffect.define();
    const marks = tr => tr.effects.filter(effect => effect.is(mark)).map(effect => effect.value);
    let state = EditorState.create({doc, extensions: [history(), EditorState.readOnly.of(true),
      EditorState.changeFilter.of(tr => {
        calls.push(['permission', event(tr)]);
        return event(tr) !== 'select.undo';
      }),
      EditorState.transactionFilter.of(tr => {
        calls.push(['filter', event(tr)]);
        if (drop && event(tr) === 'select.undo' && tr.startState.selection.main.head === 3) {
          return {userEvent: 'input.replaced', effects: mark.of(7),
            annotations: [Transaction.time.of(1150), Transaction.addToHistory.of(false)]};
        }
        return tr;
      }),
      invertedEffects.of(tr => {
        calls.push(['invert', event(tr)]);
        return marks(tr).map(value => mark.of(-value));
      }),
    ]});
    const steps = [];
    for (const op of ops) {
      let tr;
      if (typeof op === 'string') {
        assert.equal(commands[op]({state, dispatch(tx) { tr = tx; }}), tr != null);
      } else {
        const annotations = Transaction.time.of(op.time);
        tr = op.insert ? state.update({changes: {from: state.doc.length, insert: op.insert}, annotations})
          : state.update({selection: {anchor: op.head}, userEvent: 'select.pointer', annotations});
      }
      const name = tr ? event(tr) : null;
      const accepted = tr ? {event: name, time: stamp(tr, name), selection: !!tr.selection,
        scroll: tr.scrollIntoView, effects: marks(tr)} : null;
      if (tr) state = tr.state;
      steps.push({op, accepted, calls: calls.splice(0), doc: state.doc.toString(),
        head: state.selection.main.head, depth: [undoDepth(state), redoDepth(state)],
        canSelect: [canUndoSelection(state), canRedoSelection(state)],
        history: state.toJSON({history: historyField}).history});
    }
    console.log(JSON.stringify({drop, doc, steps}));
  }
} finally {
  rmSync(root, {recursive: true, force: true});
}
