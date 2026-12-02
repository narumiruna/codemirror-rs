// node crates/state/tests/fixtures/utf16_range_edits.mjs [archive-root]
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-utf16-range-edits.'));
try {
  const {load} = pinnedModules(resolve(process.argv[2] ?? root), root);
  const {EditorSelection, EditorState, MapMode, StateEffect, Text} = await load('@codemirror/state');
  const units = str => Array.from({length: str.length}, (_, i) => str.charCodeAt(i));
  const parts = doc => doc.toJSON().map(units);
  const point = StateEffect.define({map(value, changes) {
    const [index, at] = value;
    const mapped = changes.mapPos(at, -1, MapMode.TrackDel);
    return mapped == null ? undefined : [index, mapped];
  }});
  const H = '\ud83d', L = '\ude00';
  for (const input of [
    {name:'replace two halves independently', lines:[`a${H}${L}z`], selection:[[2,1],[2,3]], main:1,
      multiple:true, insert:['A',H], separator:H, structured:false},
    {name:'insert between halves and at EOF without parsing content', lines:[H+L,'a\r\n'], selection:[[1,1],[6,6]], main:0,
      multiple:true, insert:[`${H}\r\n${L}`], separator:L, structured:true},
    {name:'replace only main when multiple selections are disabled', lines:[H+L,'b'], selection:[[1,1],[3,4]], main:1,
      multiple:false, insert:[`q${L}\r`], separator:L, structured:false},
    {name:'compose overlapping per-range replacements', lines:[`a${H}${L}abcd`], selection:[[1,1],[2,2],[6,5]], main:1,
      multiple:true, edits:[{from:1,to:3,insert:[H],range:[2,2]}, {from:2,to:5,insert:['',L+'\r'],range:[4,2]}, {range:[5,5]}]},
    {name:'empty following edits still map caret and join sections', lines:[`a${H}${L}b`], selection:[[0,0],[2,2],[4,4]], main:2,
      multiple:true, edits:[{from:0,to:1,insert:[''],range:[0,0]},{from:1,to:2,insert:[''],range:[1,1]}, {range:[1,0]}]},
  ]) {
    const {name,lines,selection,main,multiple,insert,separator,structured,edits} = input;
    const state = EditorState.create({doc:Text.of(lines), selection:EditorSelection.create(selection.map(([a,b]) => EditorSelection.range(a,b)), main),
      extensions:[EditorState.allowMultipleSelections.of(multiple),...(separator ? [EditorState.lineSeparator.of(separator)] : [])]});
    let next = 0;
    const spec = insert ? state.replaceSelection(structured ? Text.of(insert) : insert.join('')) : state.changeByRange(() => {
      const {from,to,insert,range:[a,b]} = edits[next];
      return {changes:from == null ? undefined : {from,to,insert:Text.of(insert)}, range:EditorSelection.range(a,b),
        effects: point.of([next++, b])};
    });
    const stateAfter = state.update(spec).state;
    console.log(JSON.stringify({name, lines:lines.map(units), selection, main,multiple, separator:separator && units(separator),
      insert:insert?.map(units), structured, edits:edits?.map(e => ({...e, insert:e.insert?.map(units)})),
      wire:JSON.stringify(spec.changes.toJSON()), result:parts(stateAfter.doc), effects:spec.effects.map(e => e.value),
      after:{main:stateAfter.selection.mainIndex, ranges:stateAfter.selection.ranges.map(r => [r.anchor,r.head,r.from,r.to])}}));
  }
} finally {
  rmSync(root, {recursive:true, force:true});
}
