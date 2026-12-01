// node crates/state/tests/fixtures/utf16_transaction_specs.mjs <archive-root>
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-utf16-specs.'));
try {
  const {load} = pinnedModules(resolve(process.argv[2]), root);
  const {ChangeSet, EditorState, EditorSelection, Text} = await load('@codemirror/state');
  const H = '\ud83d', L = '\ude00';
  const units = str => Array.from({length: str.length}, (_, i) => str.charCodeAt(i));
  const selection = ({ranges, main}) => EditorSelection.create(ranges.map(([a,b]) => EditorSelection.range(a,b)), main);
  const single = (anchor, head = anchor) => ({ranges:[[anchor,head]], main:0});
  const describe = r => [r.anchor,r.head,r.from,r.to,r.assoc];
  const show = value => value && ({main:value.mainIndex, ranges:value.ranges.map(describe)});
  const edit = (from,to,insert) => ({from,to, insert: typeof insert == 'string' ? {raw:units(insert)} : {lines:insert.map(units)}});
  for (const [name, lines, separator, initial, specs, multiple] of [
    ['empty specs return the initial state', ['A'+H,L], '', single(2), [], false],
    ['same-position inserts use source order and keep isolated halves', ['A😀B'], '', single(2), [
      {edits:[edit(2,2,H)], selection:single(3)}, {edits:[edit(2,2,L)], scroll:true},
    ], true],
    ['last explicit selection rebases over earlier non-sequential edits', ['A😀B'], '', single(2), [
      {edits:[edit(1,2,'')], selection:single(1)}, {edits:[edit(2,3,['X',H])], selection:single(4,2)},
    ], true],
    ['sequential spec may select a caret beyond its old document length', ['A😀B'], '', single(1), [
      {edits:[edit(0,4,'q')]}, {seq:true, edits:[edit(1,1,['',H,L])], selection:single(5)},
    ], true],
    ['later sequential edits map the last explicit selection', ['😀x'], '', single(1,2), [
      {edits:[edit(1,1,[H])], selection:single(2,1), scroll:true, prepared:true},
      {seq:true, edits:[edit(0,1,'y\r\nz'),edit(2,3,'')]},
    ], true],
    ['unit separator parses only raw specs and original coordinates resume', [H+L+'x'], H, single(1), [
      {edits:[edit(1,1,`u${H}v\r\n`)]},
      {seq:true, edits:[edit(3,4,[L+'\n'])], selection:single(6,2)},
      {edits:[edit(0,1,['Z'+H,'\r'])], selection:{ranges:[[1,1],[3,4]],main:1}},
    ], true],
    ['selection-only spec maps over earlier edits then collapses to its main', ['a'+H+L,'b'], '', single(0), [
      {edits:[edit(1,1,[L+H])]}, {selection:{ranges:[[2,2],[4,5]],main:1}, scroll:true},
    ], false],
  ]) {
    const extensions = [EditorState.allowMultipleSelections.of(multiple)];
    if (separator) extensions.push(EditorState.lineSeparator.of(separator));
    const state = EditorState.create({doc:Text.of(lines), extensions, selection:selection(initial)});
    const accepted = [];
    for (const spec of specs) {
      let changes = spec.edits?.map(({from,to,insert}) => ({from,to,
        insert:insert.raw ? String.fromCharCode(...insert.raw) : Text.of(insert.lines.map(line=>String.fromCharCode(...line)))}));
      if (spec.prepared) {
        const length = spec.seq ? state.update(...accepted).newDoc.length : state.doc.length;
        changes = ChangeSet.of(changes, length, separator);
        spec.wire = JSON.stringify(changes.toJSON());
      }
      accepted.push({changes, sequential:spec.seq, selection:spec.selection ? selection(spec.selection) : undefined,
                     scrollIntoView:spec.scroll});
    }
    const tr = state.update(...accepted);
    emit({name, lines:lines.map(units), separator:units(separator), initial, multiple, specs,
      wire:JSON.stringify(tr.changes.toJSON()), inverse:JSON.stringify(tr.changes.invert(state.doc).toJSON()),
      explicit:show(tr.selection), final:show(tr.state.selection), doc:tr.newDoc.toJSON().map(units), scroll:tr.scrollIntoView});
  }
} finally {
  rmSync(root,{recursive:true, force:true});
}

function emit(row) { console.log(JSON.stringify(row)); }
