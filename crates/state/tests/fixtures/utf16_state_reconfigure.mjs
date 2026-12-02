// node crates/state/tests/fixtures/utf16_state_reconfigure.mjs [archive-root]
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-utf16-state-reconfigure.'));
try {
  const {load, pins} = pinnedModules(resolve(process.argv[2] ?? root), root);
  const {EditorSelection, EditorState, StateEffect, StateField, Text, Transaction} = await load('@codemirror/state');
  const trace = [];
  const see = s => [JSON.stringify(s.doc.toJSON()), s.selection.ranges.map(r => r.head), s.selection.mainIndex];
  const keep = StateField.define({
    update(old, tr) {
      trace.push(['update-keep', see(tr.state)]);
      return {label: old.label};
    },
    compare: (old, next) => old.label === next.label,
  });
  const keepInit = keep.init(s => {
    trace.push(['init-keep', see(s)]);
    return {label: 'kept'};
  });
  const gone = StateField.define({
    create: () => 77,
    update: () => { throw new Error('removed field updated'); },
  });
  const seed = StateField.define({
    create: () => { throw new Error('effective initializer not used'); },
    update(old) {
      trace.push(['update-seed', old]);
      return old + 1;
    },
  });
  const seedTarget = seed.init(s => {
    trace.push(['init-seed', see(s), s.field(keep).label]);
    return 100 + s.doc.length + s.selection.main.head;
  });
  const added = StateField.define({
    create(s) {
      trace.push(['create-added']);
      const value = s.field(seed);
      trace.push(['preview', see(s), value, s.field(gone, false) ?? null]);
      return value;
    },
    update(old, tr) {
      const s = tr.state;
      const value = s.field(seed);
      trace.push(['update-added', old, see(s), tr.newSelection.ranges.length, value,
        tr.startState.field(seed), tr.startState.field(gone, false) ?? null,
        s.field(gone, false) ?? null, tr.docChanged]);
      return old + value;
    },
  });
  const multi = EditorState.allowMultipleSelections.of(true);
  const start = EditorState.create({
    doc: Text.of(['a😀', '\ud800z']),
    selection: EditorSelection.create([EditorSelection.cursor(0), EditorSelection.cursor(2)], 1),
    extensions: [multi, EditorState.lineSeparator.of('::'), keepInit, seed.init(() => 10), gone,
      EditorState.transactionFilter.of(tr => { trace.push(['old-filter', tr.docChanged]); return tr; })],
  });
  const final = StateEffect.reconfigure.of([multi, added, seed, keepInit]);
  const target = StateEffect.reconfigure.of([EditorState.lineSeparator.of('|'), added, seedTarget, keepInit,
    EditorState.changeFilter.of(tr => {
      trace.push(['new-change-filter', tr.docChanged]);
      return tr.annotation(Transaction.userEvent) !== 'extend';
    }),
    EditorState.transactionFilter.of(tr => {
      trace.push(['new-filter', tr.docChanged]);
      return tr.annotation(Transaction.userEvent) === 'drop' ? [] : tr;
    }),
    EditorState.transactionExtender.of(tr => {
      trace.push(['new-extender', tr.annotation(Transaction.userEvent) ?? null, tr.docChanged]);
      return tr.annotation(Transaction.userEvent) === 'extend' ? {effects: final} : null;
    }),
  ]);
  const discarded = StateEffect.reconfigure.of([StateField.define({
    create: () => { throw new Error('discarded config was evaluated'); },
  })]);
  const names = new Map([[discarded, 'discarded'], [target, 'target'], [final, 'final']]);
  const snapshot = s => [see(s), s.lineBreak, s.facet(EditorState.allowMultipleSelections),
    s.field(seed), s.field(added, false) ?? null, s.field(gone, false) ?? null];
  const selection = EditorSelection.create([EditorSelection.cursor(0), EditorSelection.cursor(4)], 1);
  console.log(JSON.stringify({version: pins.get('@codemirror/state').version, initial: trace.splice(0), state: snapshot(start)}));
  let state = start;
  const run = (name, ...specs) => {
    const tr = state.update(...specs);
    const hooks = trace.splice(0);
    const next = tr.state;
    const fields = trace.splice(0);
    const kept = next.field(keep) === state.field(keep);
    const effects = tr.effects.map(e => names.get(e));
    console.log(JSON.stringify({name, hooks, fields, effects, kept, state: snapshot(next)}));
    state = next;
  };
  run('replace', {effects: discarded}, {
    changes: {from: 2, to: 3, insert: '\udbff::x'}, selection, effects: target,
  });
  run('drop', {effects: discarded, userEvent: 'drop'});
  run('extend', {changes: {from: 0, insert: '|y'}, selection, effects: discarded, userEvent: 'extend'});
  run('follow-up', {selection});
} finally {
  rmSync(root, {recursive: true, force: true});
}
