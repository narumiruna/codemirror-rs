// node crates/state/tests/fixtures/utf16_facet_dependencies.mjs [archive-root]
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-unit-facets.'));
try {
  const {load} = pinnedModules(resolve(process.argv[2] ?? root), root);
  const {Compartment, EditorSelection, EditorState, Facet, Prec, StateEffect, StateField} = await load('@codemirror/state');
  const calls = [];
  const setting = Facet.define({combine: values => values[0] ?? 10});
  const len = StateField.define({create: s => s.doc.length, update: (n, t) => t.docChanged ? t.newDoc.length : n});
  const typed = Facet.define({combine: values => { calls.push('combine'); return {values}; }, compare: (a, b) => a.values.join() === b.values.join(),
    enables: EditorState.changeFilter.of(() => { calls.push('enabled'); return true; })});
  const fromField = typed.from(len, n => { calls.push('field'); return n % 2; });
  const fromSetting = typed.computeN([setting], s => { calls.push('setting'); return [s.facet(setting), 0]; });
  const fromDoc = typed.compute(['doc'], s => { calls.push('doc'); return s.doc.lines; });
  const fromSelection = Facet.define();
  const selection = fromSelection.compute(['selection'], s => { calls.push('selection'); return s.selection.main.head; });
  const relay = Facet.define();
  const read = relay.compute([typed], s => { calls.push('relay'); return s.facet(typed).values.length; });
  const slot = new Compartment();
  const installed = slot.of([]);
  const firstSetting = setting.of(2), sameSetting = setting.of(2), secondSetting = setting.of(4);
  const extensions = [len, installed, read, fromField, fromDoc, selection, Prec.high(fromSetting)];
  let state = EditorState.create({doc: '😀\ud800', extensions});
  const print = (name, next, prev) => console.log(JSON.stringify({name, value: next.facet(typed), same: next.facet(typed) === prev.facet(typed),
    selected: next.facet(fromSelection), relay: next.facet(relay), setting: next.facet(setting), calls: calls.splice(0)}));
  print('create', state, state);
  for (const [name, spec] of [
    ['empty update', {}],
    ['explicit same selection', {selection: EditorSelection.single(0)}],
    ['edit leaves output equal', {changes: {from: 1, to: 2, insert: '\udfff'}}],
    ['new logical line changes output', {changes: {from: 3, insert: '\n'}}],
    ['new static dependency', {effects: slot.reconfigure(firstSetting)}],
    ['new provider with equal static output', {effects: slot.reconfigure(sameSetting)}],
    ['different static dependency', {effects: slot.reconfigure(secondSetting)}],
    ['remove dynamic providers', {effects: StateEffect.reconfigure.of([len, installed])}],
    ['restore providers', {effects: StateEffect.reconfigure.of(extensions)}],
  ]) {
    const next = state.update(spec).state;
    print(name, next, state);
    state = next;
  }
} finally {
  rmSync(root, {recursive: true, force: true});
}
