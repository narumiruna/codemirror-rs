// Run from the repository root: node crates/parity-tests/tests/fixtures/state_transaction_specs.mjs <archive directory>
import { mkdtempSync, realpathSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { pinnedModules } from './pinned_modules.mjs';

async function loadState() {
  const root = mkdtempSync(join(realpathSync(tmpdir()), 'state-transaction-specs.'));
  try {
    const { load, pins } = pinnedModules(resolve(process.argv[2]), root);
    return [await load('@codemirror/state'), pins.get('@codemirror/state')];
  } finally {
    rmSync(root, {recursive: true, force: true});
  }
}
const [state, { name, version, integrity }] = await loadState();
const { Annotation, EditorSelection, EditorState, MapMode, StateEffect, StateField, Transaction } = state;

const tag = Annotation.define();
const point = StateEffect.define({map([label, at], changes) {
  const mapped = changes.mapPos(at, 1, MapMode.TrackDel);
  return mapped == null ? undefined : [label, mapped];
}});
const tags = tx => tx.annotations.filter(a => a.type === tag).map(a => a.value);
const points = tx => tx.effects.filter(e => e.is(point)).map(e => e.value);
// Translate logical UTF-16 offsets to bytes in the normalized native document.
const byte = (doc, at) => Buffer.byteLength(doc.slice(0, at));
const selection = (doc, sel) => ({ main: sel.mainIndex, ranges: sel.ranges.map(r =>
  [byte(doc, r.anchor), byte(doc, r.head), r.assoc]) });
const mixed = () => [
  {sequential: true, changes: {from: 4, insert: 'X::猫'}, selection: EditorSelection.single(7),
   effects: point.of(['first', 7]), annotations: tag.of('one'), userEvent: 'input.type'},
  {changes: {from: 5, to: 7, insert: 'Q'},
   selection: EditorSelection.create([EditorSelection.cursor(3, 1), EditorSelection.range(7, 4)], 1),
   effects: point.of(['original', 6]), annotations: tag.of('two'), userEvent: 'later'},
  {sequential: true, changes: {from: 8, to: 10, insert: '🦊'},
   effects: point.of(['sequential', 10]), scrollIntoView: true},
];
const proposal = () => ({changes: {from: 4, to: 6, insert: 'YY'},
  selection: EditorSelection.single(5), effects: point.of(['proposal', 5]), userEvent: 'proposal'});

function replay(name, input, rewrite = null, clear = false) {
  const calls = [];
  const record = (stage, tx) => calls.push([
    stage, tx.annotation(Transaction.userEvent) ?? null, tx.docChanged, tx.scrollIntoView,
    tags(tx), points(tx).map(([label]) => label),
  ]);
  const extender = (label, scroll) => EditorState.transactionExtender.of(tx => {
    record(label, tx);
    return {effects: point.of([label, tx.newDoc.length]), annotations: tag.of(label), scrollIntoView: scroll};
  });
  const field = StateField.define({create: () => 0, update: (n, tx) => {
    record('field', tx);
    return n + 1;
  }});
  const state = EditorState.create({doc: 'a😀::bcdef', selection: EditorSelection.single(3), extensions: [
    EditorState.lineSeparator.of('::'), EditorState.allowMultipleSelections.of(true),
    EditorState.changeFilter.of(tx => { record('change', tx); return rewrite == null; }),
    EditorState.transactionFilter.of(tx => { record('outer', tx); return clear ? [] : [tx]; }),
    EditorState.transactionFilter.of(tx => { record('inner', tx); return rewrite ?? tx; }),
    extender('left', false), extender('right', true), field,
  ]});
  const tx = state.update(...input);
  const resolved_calls = calls.length;
  const doc = tx.newDoc.toString(), source = state.doc.toString();
  const changes = [];
  tx.changes.iterChanges((from, to, _, __, insert) => {
    changes.push([byte(source, from), byte(source, to), insert.toString()]);
  }, true);
  const next = tx.state;
  return {name, doc, changes, display: next.sliceDoc(),
    explicit: tx.selection ? selection(doc, tx.selection) : null, selection: selection(doc, next.selection),
    effects: points(tx).map(([label, pos]) => [label, byte(doc, pos)]),
    tag: tx.annotation(tag) ?? null, tags: tags(tx), resolved_calls, calls, field: next.field(field)};
}

const bypass = mixed();
bypass[2].filter = false;
console.log(JSON.stringify({pin: {name, version, integrity}}));
for (const row of [
  replay('mixed', mixed()),
  replay('replacement', [proposal()], bypass),
  replay('cleared', [proposal()], mixed(), true),
  replay('later-bypass', bypass),
  replay('first-bypass', [{...proposal(), filter: false}]),
  replay('empty', []),
]) console.log(JSON.stringify(row));
