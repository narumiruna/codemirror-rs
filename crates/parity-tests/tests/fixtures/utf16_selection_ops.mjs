// node crates/parity-tests/tests/fixtures/utf16_selection_ops.mjs <archive-root>
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-utf16-selection-ops.'));
try {
  const {load} = pinnedModules(resolve(process.argv[2]), root);
  const {EditorSelection, EditorState, Text} = await load('@codemirror/state');
  const {history, historyField} = await load('@codemirror/commands');
  const make = ([anchor, head, assoc, bidi, goal, undirected]) => undirected
    ? EditorSelection.undirectionalRange(anchor, head)
    : EditorSelection.range(anchor, head, goal ?? undefined, bidi, assoc);
  const observe = r => [r.anchor, r.head, r.from, r.to, r.assoc, r.bidiLevel, r.goalColumn?.toString() ?? null, r.undirectional];
  const show = s => ({ranges: s.ranges.map(observe), main: s.mainIndex});
  const emit = row => console.log(JSON.stringify(row));
  for (const [name, range, from, to, assoc] of [
    ['bracket the anchor and reset metadata', [2,1,1,4,2], 1, 3, 0],
    ['equal distances choose the second argument', [3,3,-1,2,4], 4, 2, 0],
    ['extend away from the anchor with explicit association', [4,2,1,3,9], 0, 1, -1],
    ['point at anchor clears direction and metadata', [4,1,0,null,null,true], 4, 4, 0],
  ]) {
    emit({kind:'extend', name, range, from, to, assoc, result:observe(make(range).extend(from,to,assoc))});
  }
  for (const [name, a, b] of [
    ['caret association is optional in equality', [2,2,-1,0,3], [2,2,1,6,3]],
    ['goal column always matters', [2,2,1,0,3], [2,2,1,0,4]],
    ['nonempty association and direction flag are ignored', [1,3,0,null,null,true], [1,3,1,4]],
    ['position is never ignored', [1,2], [2,1]],
  ]) {
    const one = make(a), two = make(b);
    const first = EditorSelection.create([one]), second = EditorSelection.create([two]);
    emit({kind:'equals', name, a, b,
      result:[one.eq(two),one.eq(two,true),first.eq(second),first.eq(second,true)]});
  }
  const ranges = [[1,1,1,2,7], [4,6,-1,3,5], [8,7,1,4,8]];
  const selection = EditorSelection.create(ranges.map(make), 1);
  for (const [name, op, range, extra] of [
    ['addition moves the main index after sort', 'add', [0,0,-1,1,3], false],
    ['addition merges caret at boundary', 'add', [6,6,1,4,2], true],
    ['replacement merges into a new main range', 'replace', [4,8], 0],
    ['default replacement targets the main selection', 'replace', [2,1,1,3,6], null],
    ['single keeps the main range metadata', 'single', null, null],
    ['wire roundtrip resets the range metadata', 'json', null, null],
  ]) {
    const result = op == 'add' ? selection.addRange(make(range), extra)
      : op == 'replace' ? selection.replaceRange(make(range), extra ?? undefined)
      : op == 'single' ? selection.asSingle()
      : EditorSelection.fromJSON(selection.toJSON());
    emit({kind:'selection', name, ranges, main:selection.mainIndex, op, range, extra,
      wire:JSON.stringify(selection.toJSON()), rangeWire:JSON.stringify(selection.main.toJSON()), result:show(result)});
  }
  const json = '{"ranges":[{"anchor":5,"head":3},{"anchor":1,"head":4}],"main":1}';
  emit({kind:'restore', name:'wire keeps source order even for overlapping ranges', wire:json,
    result:show(EditorSelection.fromJSON(JSON.parse(json)))});

  let state = EditorState.create({doc:Text.of(['A😀B']), selection:EditorSelection.single(2), extensions:history()});
  const select = (goal, assoc) => EditorSelection.create([EditorSelection.cursor(2, assoc, 1, goal)]);
  state = state.update({changes:{from:2,insert:'x'}, selection:select(1,-1)}).state;
  const updates = [[4,-1], [4,1], [5,1], [7,-1]];
  let fields = [];
  for (const [goal, assoc] of updates) {
    state = state.update({selection:select(goal, assoc)}).state;
    fields.push(JSON.stringify(state.toJSON({history:historyField}).history));
  }
  emit({kind:'history', name:'selection-only history uses the pinned goal-column comparison', updates, fields});
} finally {
  rmSync(root, {recursive:true, force:true});
}
