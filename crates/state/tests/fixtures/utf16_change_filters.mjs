// node crates/state/tests/fixtures/utf16_change_filters.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-utf16-change-filters.'));
try {
  const {load} = pinnedModules(resolve(process.argv[2]), root);
  const {ChangeSet, EditorSelection, EditorState, Text} = await load('@codemirror/state');
  const wire = value => JSON.stringify(value.toJSON());
  const describe = selection => selection ? {
    main: selection.mainIndex,
    ranges: selection.ranges.map(r => [r.anchor, r.head, r.assoc]),
  } : null;
  const doc = Text.of(['a😀bcdef']);
  const initial = EditorSelection.single(3);
  const first = ChangeSet.of([
    {from: 1, insert: '\ud83d'}, {from: 2, to: 3, insert: 'Z'}, {from: 3, insert: 'X'},
    {from: 5, to: 6, insert: 'Q'}, {from: 6, insert: '\ude00'}, {from: 7, to: 8},
  ], doc.length);
  const second = ChangeSet.of([
    {from: first.newLength, insert: Text.of(['\udc00', 'q'])},
  ], first.newLength);
  const explicit = EditorSelection.create([
    EditorSelection.cursor(0), EditorSelection.range(second.newLength, 3),
  ], 1);
  const mixed = (selection = explicit) => [
    {changes: first, filter: true},
    {changes: second, selection, sequential: true, scrollIntoView: true, filter: true},
  ];
  const splitInserts = [{changes: ChangeSet.fromJSON([1, [0, 'x'], [0, 'y'], 7])}];

  for (const [name, decisions, specs, optOut] of [
    ['join out-of-order, overlapping, and touching lists on one merged proposal', [[[4, 6], [7, 7]], true, [[2, 4]], [[5, 7]]], mixed()],
    ['keep the shared edge within one list', [[[2, 3], [3, 5]], true], mixed()],
    ['an empty second list joins the shared edge', [[[2, 3], [3, 5]], []], mixed()],
    ['false short-circuits after protection and maps the explicit selection back', [[[2, 5]], true, false, true], mixed()],
    ['map the implicit selection over accepted changes only', [[[2, 4]], [[4, 7]]], mixed(null)],
    ['filter false on the first spec skips all callbacks', [false], mixed(), 0],
    ['filter false on the later spec skips all callbacks', [false], mixed(), 1],
    ['allow alone leaves split insertion sections intact', [true, true], splitInserts],
    ['empty protection runs the explicit split path', [[]], splitInserts],
    ['run callbacks even on no specs', [true, false, true], []],
    ['selection-only callbacks see the explicit selection before collapse', [true], [
      {selection: EditorSelection.create([EditorSelection.cursor(0), EditorSelection.range(7, 3)], 1)},
    ]],
  ]) {
    if (optOut !== undefined) specs[optOut].filter = false;
    const calls = [];
    let proposal = null;
    const extensions = decisions.map((decision, i) => EditorState.changeFilter.of(tr => {
      const observed = {
        changes: wire(tr.changes), doc: wire(tr.newDoc), start: wire(tr.startState.doc),
        explicit: describe(tr.selection), selection: describe(tr.newSelection), scroll: tr.scrollIntoView,
      };
      if (proposal) assert.deepEqual(observed, proposal, name);
      proposal = observed;
      calls.push(i);
      return Array.isArray(decision) ? decision.flat() : decision;
    }));
    const state = EditorState.create({doc, selection: initial, extensions});
    const result = state.update(...specs);
    console.log(JSON.stringify({
      name, doc: wire(doc), initial: wire(initial), decisions, calls, proposal,
      specs: specs.map(spec => ({...spec,
        changes: spec.changes && wire(spec.changes), selection: spec.selection && wire(spec.selection),
      })),
      result: {
        changes: wire(result.changes), doc: wire(result.newDoc), explicit: describe(result.selection),
        selection: describe(result.state.selection), scroll: result.scrollIntoView,
        inverse: wire(result.changes.invert(doc)),
      },
    }));
  }
} finally {
  rmSync(root, {recursive: true, force: true});
}
