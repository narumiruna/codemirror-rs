// node crates/parity-tests/tests/fixtures/collab_unit_effects.mjs [archive-root]
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-unit-collaboration.'));
try {
  const {load} = pinnedModules(resolve(process.argv[2] ?? root), root);
  const {ChangeSet, EditorSelection, EditorState, MapMode, StateEffect, StateField, Text, Transaction} = await load('@codemirror/state');
  const {collab, getClientID, getSyncedVersion, rebaseUpdates, receiveUpdates, sendableUpdates} = await load('@codemirror/collab');
  const {history, undo, undoDepth, redoDepth} = await load('@codemirror/commands');
  const wire = value => JSON.stringify(value.toJSON());
  const calls = [];
  const point = StateEffect.define({map(value, desc) {
    const [name, at] = value;
    const after = desc.mapPos(at, -1, MapMode.TrackDel);
    calls.push(['map', name, at, desc.length, desc.newLength, after]);
    return after == null ? undefined : [name, after];
  }});
  const list = effects => effects.filter(effect => effect.is(point)).map(effect => effect.value);
  const latest = StateField.define({create: () => [], update: (_, tr) => list(tr.effects)});
  const doc = Text.of(['a😀bc', '\ud800Z']);
  const initial = EditorSelection.create([EditorSelection.cursor(2), EditorSelection.range(7, 4)], 1);
  const version = 17;
  const peers = ['a', 'b', 'c'];
  const states = new Map(peers.map(clientID => [clientID, EditorState.create({doc, selection: initial, extensions: [
    EditorState.allowMultipleSelections.of(true), history(),
    EditorState.changeFilter.of(tr => { calls.push(['change', clientID, wire(tr.changes)]); return true; }),
    EditorState.transactionFilter.of(tr => { calls.push(['filter', clientID, wire(tr.changes)]); return tr; }),
    EditorState.transactionExtender.of(tr => { calls.push(['extend', clientID, wire(tr.changes), !!tr.annotation(Transaction.remote)]); return null; }),
    collab({clientID, startVersion: version, sharedEffects(tr) {
      calls.push(['share', clientID, wire(tr.changes), wire(tr.startState.doc), wire(tr.newDoc), tr.state.field(latest)]);
      return tr.effects.filter(effect => effect.is(point) && effect.value[0].startsWith('share-'));
    }}),
    latest,
  ]})]));
  const log = [];
  let authority = doc;
  const stamp = time => time >= 1000 ? 'default' : time;
  const updates = queue => queue.map(update => ({id: update.clientID, changes: wire(update.changes), points: list(update.effects),
    origin: update.origin ? [wire(update.origin.changes), stamp(update.origin.annotation(Transaction.time))] : null}));
  const steps = [];
  for (const action of [
    {op: 'local', id: 'b', changes: [[0, 0, '\udc00'], [1, 3, 'Y']], points: [['share-b', 2], ['private-b', 5]], time: 101},
    {op: 'submit', id: 'b'},
    {op: 'receive', id: 'b'},
    {op: 'local', id: 'a', points: [['share-dropped', 2], ['share-a', 4]], time: 110},
    {op: 'local', id: 'a', changes: [[6, 7, '\ude00Q']], points: [['share-a-edit', 6]], time: 120},
    {op: 'local', id: 'a', selection: [3, 1], points: [['private-a', 1]], time: 130},
    {op: 'rebase', id: 'a', mode: 'described'},
    {op: 'submit', id: 'a'},
    {op: 'rebase', id: 'a', mode: 'mixed'},
    {op: 'local', id: 'b', changes: [[2, 2, 'M']], points: [['share-pending', 2]], time: 140},
    {op: 'receive', id: 'b'},
    {op: 'receive', id: 'a'},
    {op: 'receive', id: 'c'},
    {op: 'rebase', id: 'b', mode: 'mixed'},
    {op: 'submit', id: 'b'},
    {op: 'receive', id: 'a'},
    {op: 'receive', id: 'b'},
    {op: 'receive', id: 'c'},
    {op: 'local', id: 'c', points: [['share-final', 1]], time: 160},
    {op: 'rebase', id: 'c', mode: 'full'},
    {op: 'submit', id: 'c'},
    {op: 'receive', id: 'a'},
    {op: 'receive', id: 'b'},
    {op: 'receive', id: 'c'},
    {op: 'undo', id: 'b'},
    {op: 'submit', id: 'b'},
    {op: 'receive', id: 'b'},
    {op: 'receive', id: 'a'},
    {op: 'receive', id: 'c'},
  ]) {
    calls.length = 0;
    const {op, id} = action;
    const state = states.get(id);
    const from = getSyncedVersion(state);
    let tr = null, accepted = null, updateWire = null;
    if (op === 'local') {
      const changes = ChangeSet.of((action.changes ?? []).map(([from, to, insert]) => ({from, to, insert})), state.doc.length);
      updateWire = wire(changes);
      tr = state.update({changes, selection: action.selection && EditorSelection.single(...action.selection),
        annotations: Transaction.time.of(action.time), effects: action.points.map(value => point.of(value))});
    } else if (op === 'submit') {
      const pending = sendableUpdates(state).map(({clientID, effects, changes}) => ({clientID, effects, changes}));
      const rebased = rebaseUpdates(pending, log.slice(from - version));
      for (const update of rebased) authority = update.changes.apply(authority);
      log.push(...rebased);
      accepted = updates(rebased);
    } else if (op === 'rebase') {
      const suffix = log.slice(from - version).map((entry, index) =>
        action.mode === 'described' || action.mode === 'mixed' && index % 2 === 0
          ? {...entry, changes: entry.changes.desc} : entry);
      accepted = updates(rebaseUpdates(sendableUpdates(state), suffix));
    } else if (op === 'undo') {
      assert.ok(undo({state, dispatch(transaction) { tr = transaction; }}));
    } else {
      tr = receiveUpdates(state, log.slice(from - version));
    }
    let transaction = null;
    if (tr) {
      const next = tr.state;
      states.set(id, next);
      transaction = {changes: wire(tr.changes), effects: list(tr.effects), remote: tr.annotation(Transaction.remote) ?? null,
        add: tr.annotation(Transaction.addToHistory) ?? null};
    }
    const snapshots = peers.map(peer => {
      const s = states.get(peer);
      return [getClientID(s), getSyncedVersion(s), wire(s.doc), wire(s.selection), s.field(latest), updates(sendableUpdates(s)),
        [undoDepth(s), redoDepth(s)]];
    });
    steps.push({action: {...action, changes: undefined}, updateWire, accepted, transaction,
      authority: wire(authority), snapshots, calls: calls.slice()});
  }
  console.log(JSON.stringify({doc: wire(doc), initial: wire(initial), version, peers, steps}));
} finally {
  rmSync(root, {recursive: true, force: true});
}
