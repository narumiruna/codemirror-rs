// node crates/state/tests/fixtures/utf16_protected_edits.mjs <archive-root>
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(),'codemirror-utf16-protected.'));
try {
  const {load} = pinnedModules(resolve(process.argv[2]), root);
  const {ChangeSet, EditorState, EditorSelection, Text} = await load('@codemirror/state');
  const H = '\ud83d', L = '\ude00';
  const units = str => Array.from({length:str.length},(_,i)=>str.charCodeAt(i));
  const show = s => ({main:s.mainIndex, ranges:s.ranges.map(r=>[r.anchor,r.head,r.from,r.to,r.assoc])});
  const cases = [
    ['replacement starts outside the protected half', ['A😀B','C\r\n'], [[1,4,[L,'\r']]], [[2,3]]],
    ['replacement starts inside protection and crosses a stored break', ['A😀B',H+'x'], [[2,6,[L,'\n']]], [[2,4]]],
    ['touching boundaries allow point insertions but block their interiors', ['A😀Bxy'],
      [[1,1,[H]],[2,2,[L]],[3,3,['forbidden']],[4,4,['',H]]], [[1,2],[2,4]]],
    ['empty protection splits a section without denying units', [H+'x'+L], [[0,3,['a',H,L]]], [[1,1]]],
    ['ranges protect chunks of empty and unchanged sections', [H,'',L],
      [[0,1,['']],[2,4,[H+'\r\n']],[4,4,[L]]], [[0,1],[2,3]]],
    ['reject all edits and map a reversed selection back', [H,L], [[1,2,['X',L]],[3,3,['Y']]], false],
    ['empty filter canonicalizes decoded sections', ['😀AB'], '[[1],[1],2,[0,"\\ud83d"]]', []],
  ];
  for(const [name, lines, edits, protection] of cases) {
    const doc = Text.of(lines);
    const changes = typeof edits === 'string' ? ChangeSet.fromJSON(JSON.parse(edits))
      : ChangeSet.of(edits.map(([from,to,lines])=>({from,to,insert:Text.of(lines)})), doc.length);
    const length = changes.newLength;
    const explicit = EditorSelection.create([EditorSelection.range(length, Math.min(2,length))]);
    const state = EditorState.create({doc,extensions:EditorState.changeFilter.of(()=>protection === false ? false : protection.flat())});
    const tr = state.update({changes,selection:explicit,scrollIntoView:true});
    const split = protection === false ? null : changes.filter(protection.flat());
    const gaps = [], individual = [], groups = [];
    tr.changes.iterGaps((a,b,length)=>gaps.push([a,a+length,b,b+length]));
    tr.changes.iterChangedRanges((a,b,c,d)=>individual.push([a,b,c,d]),true);
    tr.changes.iterChangedRanges((a,b,c,d)=>groups.push([a,b,c,d]));
    const touches = Array.from({length:doc.length + 1}, (_, at) =>
      [tr.changes.touchesRange(at), tr.changes.touchesRange(at, Math.min(at + 1, doc.length))]);
    console.log(JSON.stringify({name,lines:lines.map(units),protection,input:JSON.stringify(changes.toJSON()),
      explicit:JSON.stringify(explicit.toJSON()), allowed:JSON.stringify(tr.changes.toJSON()),
      denied:split && JSON.stringify(split.filtered.toJSON()), selection:show(tr.state.selection),
      doc:tr.newDoc.toJSON().map(units), scroll:tr.scrollIntoView, gaps, individual, groups, touches}));
  }
  const zeroGap = ChangeSet.fromJSON([[0,H],0,[0,L],1,[0,H],0,[0,L]]);
  const groups = [];
  zeroGap.iterChangedRanges((a,b,c,d)=>groups.push([a,b,c,d]));
  console.log(JSON.stringify({name:'a serialized zero-width unchanged section separates change groups',
    input:JSON.stringify(zeroGap.toJSON()), groupsOnly:groups}));

  const split = ChangeSet.fromJSON([[1],[1],2]);
  console.log(JSON.stringify({name:'mapping a concrete edit description can join deletions',
    input:JSON.stringify(split.toJSON()), mapped:JSON.stringify(split.mapDesc(ChangeSet.empty(4),true).desc.toJSON()),
    asDesc:JSON.stringify(split.desc.mapDesc(ChangeSet.empty(4),true).toJSON())}));
  for (const [name, input, over, forced, before] of [
    ['mismatched explicit terminal gaps reject a map', [1,[1,H],0], [1,[1,L]], false, true],
    ['mismatched terminal zero gap on the other side rejects', [1,[1,H]], [1,[1,L],0], false, false],
    ['matching terminal gaps can be consumed', [1,[1,H],0], [1,[1,L],0], false, true],
    ['an identity shortcut preserves extra sections', [1,[1,H],0], [2], false, false],
    ['concrete mapDesc does not skip an identity map', [1,[1,H],0], [2], true, false],
    ['concrete mapDesc retains inserted text when joining deletes', [[1],[1],1,[0,L]], [3], true, true],
  ]) {
    const a = ChangeSet.fromJSON(input), b = ChangeSet.fromJSON(over);
    let wire;
    try { wire = JSON.stringify((forced ? a.mapDesc(b,before) : a.map(b,before)).toJSON()); }
    catch (error) {
      if (!error.message.includes('Mismatched change set lengths')) throw error;
      wire = null;
    }
    console.log(JSON.stringify({name,input:JSON.stringify(input),over:JSON.stringify(over),forced,before,wire}));
  }
} finally {
  rmSync(root,{recursive:true,force:true});
}
