// node crates/state/tests/fixtures/utf16_stock_dependencies.mjs [archive-root]
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-unit-stock-deps.'));
try {
  const {load} = pinnedModules(resolve(process.argv[2] ?? root), root);
  const {Compartment, EditorSelection, EditorState, Facet, Prec, Text} = await load('@codemirror/state');
  const counts = [];
  const values = Facet.define();
  const watch = (name, dep, read) => values.compute([dep], state => { counts.push(name); return read(state); });
  const maps = new Compartment(), policies = new Compartment();
  const shared = {key: '\ud800<$01|$2|$$|$0|$20|$999999999999999999999999>', blank: ''};
  const one = EditorState.phrases.of(shared);
  const alsoOne = EditorState.phrases.of(shared);
  const two = EditorState.phrases.of({key: 'lower', other: 'second'});
  const duplicate = EditorState.phrases.of({key: '\ud800<$01|$2|$$|$0|$20|$999999999999999999999999>', blank: ''});
  const lenses = [
    watch('separator', EditorState.lineSeparator, s => s.facet(EditorState.lineSeparator) ?? ''),
    watch('tab size', EditorState.tabSize, s => s.tabSize),
    watch('read only', EditorState.readOnly, s => s.readOnly),
    watch('multiple selections', EditorState.allowMultipleSelections, s => s.facet(EditorState.allowMultipleSelections)),
    watch('phrase maps', EditorState.phrases, s => JSON.stringify(s.phrase('key', '\udfff', '😺'))),
  ];
  const policy = (sep, tab, multi, read) => [EditorState.lineSeparator.of(sep), EditorState.tabSize.of(tab),
    EditorState.readOnly.of(read), EditorState.allowMultipleSelections.of(multi)];
  let state = EditorState.create({doc: Text.of(['\ud800', 'e😺']), extensions: [lenses, maps.of([one, two]), policies.of([])]});
  const print = name => console.log(JSON.stringify({name, values: state.facet(values), counts: counts.splice(0),
    blank: state.phrase('blank', 'x'), fallback: state.phrase('other'), noArgs: JSON.stringify(state.phrase('key')),
    selection: state.selection.ranges.length,
    phraseMaps: state.facet(EditorState.phrases).length}));
  print('initial');
  for (const [name, spec] of [
    ['explicit defaults do not invalidate the same effective values', {effects: policies.reconfigure([EditorState.tabSize.of(4), EditorState.readOnly.of(false), EditorState.allowMultipleSelections.of(false)])}],
    ['explicit LF is distinct from the default parse policy', {effects: policies.reconfigure(policy('\n', 4, false, false))}],
    ['higher duplicate map retains identity and order', {effects: maps.reconfigure([Prec.low(one), Prec.high(one), two])}],
    ['distinct registrations of the same object both count', {effects: maps.reconfigure([one, alsoOne, two])}],
    ['reordering two identical map inputs keeps the output', {effects: maps.reconfigure([alsoOne, one, two])}],
    ['removing one of two identical maps invalidates', {effects: maps.reconfigure([alsoOne, two])}],
    ['equal text with a new map invalidates', {effects: maps.reconfigure([duplicate, two])}],
    ['map order chooses translations', {effects: maps.reconfigure([two, duplicate])}],
    ['new static policies read in reconfiguration but use old selection policy', {effects: policies.reconfigure(policy('\r\n', 8, true, true)),
      selection: EditorSelection.create([EditorSelection.cursor(0), EditorSelection.cursor(3)], 1)}],
    ['new selection policy applies to later transactions', {selection: EditorSelection.create([EditorSelection.cursor(0), EditorSelection.cursor(3)], 1)}],
    ['remove stock inputs and restore defaults', {effects: [maps.reconfigure([]), policies.reconfigure([])]}],
  ]) {
    state = state.update(spec).state;
    print(name);
  }
} finally {
  rmSync(root, {recursive: true, force: true});
}
