// node crates/state/tests/fixtures/utf16_extension_graph.mjs [archive-root]
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-unit-extension-graph.'));
try {
  const {load} = pinnedModules(resolve(process.argv[2] ?? root), root);
  const {Compartment, EditorSelection, EditorState, Prec, StateEffect, StateField, Text} = await load('@codemirror/state');
  const wire = value => JSON.stringify(value.toJSON());
  const calls = [];
  const outer = new Compartment(), inner = new Compartment();
  const filter = name => EditorState.changeFilter.of(tr => { calls.push([name, wire(tr.changes)]); return true; });
  const shared = filter('shared');
  const first = StateField.define({create: () => ({}), update: value => value});
  const label = StateField.define({create: () => 'default', update: value => value,
    fromJSON: value => value, toJSON: value => value});
  const base = [filter('base'), first, EditorState.tabSize.of(3), EditorState.lineSeparator.of('::')];
  const inside = [filter('inside'), label.init(() => 'inside')];
  const insideNext = [filter('next-inside'), label.init(() => 'next-inside')];
  const insideSlot = inner.of(inside);
  const original = [filter('outer'), EditorState.tabSize.of(7), EditorState.readOnly.of(true), insideSlot];
  const changed = [Prec.high([filter('higher'), shared, EditorState.tabSize.of(8), EditorState.lineSeparator.of('|'),
    label.init(() => 'replacement')])];
  const outerSlot = outer.of(original);
  const layout = [Prec.low(shared), base, outerSlot];
  const inputs = {initial: layout, first: [base, outerSlot, outerSlot], base: [base]};
  const names = new Map([[original, 'original'], [changed, 'changed'], [inside, 'inside'], [insideNext, 'insideNext']]);
  let state = EditorState.create({doc: Text.of(['a😀', '\ud800z']), selection: EditorSelection.single(2), extensions: layout});
  const frame = (s, previous) => ({doc: wire(s.doc), selection: wire(s.selection), tab: s.tabSize, sep: s.lineBreak, readOnly: s.readOnly,
    outer: names.get(outer.get(s)) ?? null, inner: names.get(inner.get(s)) ?? null,
    field: s.field(label, false) ?? null, kept: s.field(first) === previous.field(first), calls: calls.splice(0)});
  console.log(JSON.stringify({name: 'initial', ...frame(state, state)}));
  for (const [name, edit, effects] of [
    ['replace nested slot', '::x', [inner.reconfigure(insideNext)]],
    ['higher precedence wins and moves a reused provider', '||q', [outer.reconfigure(changed)]],
    ['resolve with new priorities and separator', '|n', []],
    ['root replacement retains a live override and deduplicates slot identity', null, [StateEffect.reconfigure.of(inputs.first)]],
    ['removing a slot drops its saved override', null, [StateEffect.reconfigure.of(inputs.base)]],
    ['append starts with default nested content after removal', null, [StateEffect.appendConfig.of(outerSlot)]],
    ['effect for inactive slot is used if final root installs it', null,
      [StateEffect.reconfigure.of(inputs.base), outer.reconfigure(changed), StateEffect.appendConfig.of(outerSlot)]],
  ]) {
    const tr = state.update({changes: edit === null ? undefined : {from: 0, insert: edit}, effects});
    console.log(JSON.stringify({name, ...frame(tr.state, state)}));
    state = tr.state;
  }
  const json = state.toJSON();
  json.label = 'decoded';
  const restored = EditorState.fromJSON(json, {extensions: layout}, {label});
  console.log(JSON.stringify({name: 'restore named value with root slots, not old overrides', input: JSON.stringify(json), ...frame(restored, state)}));
} finally {
  rmSync(root, {recursive: true, force: true});
}
