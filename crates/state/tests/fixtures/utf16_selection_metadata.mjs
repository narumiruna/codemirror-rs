// node crates/state/tests/fixtures/utf16_selection_metadata.mjs <archive-root>
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-utf16-selection-metadata.'));
try {
  const {load} = pinnedModules(resolve(process.argv[2]), root);
  const {EditorSelection, EditorState, Text} = await load('@codemirror/state');
  const goal = v => v == null ? undefined : Number(v);
  function range([kind, a, b, c, d, e]) {
    switch (kind) {
      case 'single': return EditorSelection.single(a, b).main;
      case 'new': return EditorSelection.range(a, b);
      case 'cursor': return EditorSelection.cursor(a, b, c, goal(d));
      case 'range': return EditorSelection.range(a, b, goal(c), d, e);
      case 'undirectional': return EditorSelection.undirectionalRange(a, b);
      default: throw new Error(kind);
    }
  }
  const readGoal = v => v === undefined ? null : Object.is(v, -0) ? '-0' : String(v);
  const readRange = r => [r.anchor, r.head, r.from, r.to, r.empty, r.assoc, r.bidiLevel, readGoal(r.goalColumn), r.undirectional];
  const readSelection = s => ({main:s.mainIndex, ranges:s.ranges.map(readRange)});
  const H = '\ud83d', L = '\ude00';
  for (const input of [
    {name:'constructor defaults and explicit metadata', main:3, ranges:[
      ['single',0,0], ['new',1,2], ['new',4,3], ['cursor',1,1,9,2.75],
      ['range',0,2,0,0,1], ['range',2,1,-1.25,2,-1],
      ['cursor',6,-1,null,'Infinity'], ['range',7,7,'NaN',1,0], ['cursor',8,0,0,'-0'],
      ['undirectional',3,5], ['undirectional',8,7],
    ]},
    {name:'sort and merge with the later range direction', main:2, ranges:[
      ['cursor',9,-1,5,4], ['range',6,3,2,1,-1], ['range',1,4,3,2,1], ['undirectional',11,12],
    ]},
    {name:'normalize duplicate and touching carets but keep adjacent spans', main:3, ranges:[
      ['cursor',1,1,2,3], ['cursor',1,-1,4,5], ['range',3,5,6,1,1], ['cursor',5,1,0,7],
      ['range',5,7,8,2,1], ['range',8,10,9,3,1], ['undirectional',9,11],
    ]},
    {name:'explicit map side is independent of stored association inside a pair', main:1, lines:[H+L+'abcdefghi'],
      ranges:[['cursor',1,1,3,12.5], ['range',5,3,9.75,2,-1], ['undirectional',7,9]],
      changes:[{from:1,insert:'x'}, {from:3,insert:'y'}, {from:5,insert:'z'}, {from:7,to:9}]},
    {name:'crossed endpoints retain metadata and inversion flag', lines:['x'+H+L+'yz'],
      ranges:[['range',3,1,8.5,2,-1]], changes:[{from:0,to:5,insert:'qr'}]},
    {name:'mapping can coalesce carets and reset metadata', main:1, lines:[H+L+'z'],
      ranges:[['cursor',1,1,3,12.5], ['cursor',2,-1,4,25], ['undirectional',2,3]],
      changes:[{from:1,to:2}]},
    {name:'an empty map keeps original metadata', lines:[H+L+'xyz'],
      ranges:[['cursor',1,1,3,'-Infinity'], ['range',4,2,8.5,2,-1]], changes:[]},
    {name:'configured replacement creates new carets and JSON drops metadata', main:1,
      lines:[H+L+'ab',H+'xyz','Q'], separator:'||', multiple:true, insert:H+'||'+L,
      ranges:[['cursor',1,1,3,24.5], ['range',8,6,33.5,2,-1], ['undirectional',10,11]]},
    {name:'deleting touching spans merges the replacement carets', main:1,
      lines:[H+L+'z'], multiple:true, insert:'',
      ranges:[['range',1,0,12.5,3], ['undirectional',1,2]]},
    {name:'single-range config keeps the selected range metadata until replaced', main:1,
      lines:[H+L+'ab',H+'xyz','Q'], separator:'||', multiple:false, insert:H+'||'+L,
      ranges:[['cursor',1,1,3,24.5], ['range',8,6,33.5,2,-1], ['undirectional',10,11]]},
  ]) {
    const {name, lines, ranges, main = 0, multiple = true, separator, insert, changes} = input;
    const constructed = ranges.map(range);
    const selection = EditorSelection.create(constructed, main);
    const result = {constructed:constructed.map(readRange), selection:readSelection(selection)};
    const config = {extensions:[EditorState.allowMultipleSelections.of(multiple),
      ...(separator ? [EditorState.lineSeparator.of(separator)] : [])]};
    if (lines) {
      const state = EditorState.create({doc:Text.of(lines), selection, ...config});
      if (changes) {
        const set = state.changes(changes);
        result.changes = JSON.stringify(set.toJSON());
        result.maps = [-1, 1].map(side => ({
          ranges:constructed.map(r => readRange(r.map(set.desc, side))),
          selection:readSelection(selection.map(set, side)),
        }));
        result.update = readSelection(state.update({changes:set}).state.selection);
      } else {
        const snapshot = state => {
          const json = state.toJSON();
          return {
            lines:JSON.stringify(state.doc.toJSON()),
            selection:readSelection(state.selection),
            wire:JSON.stringify(json),
            restored:readSelection(EditorState.fromJSON(json, config).selection),
          };
        };
        const spec = state.replaceSelection(insert);
        result.before = snapshot(state);
        result.replacement = {changes:JSON.stringify(spec.changes.toJSON()), selection:readSelection(spec.selection)};
        result.after = snapshot(state.update(spec).state);
      }
    }
    console.log(JSON.stringify({name, ranges, main, multiple,
      lines:lines && JSON.stringify(lines), separator, insert:insert == null ? undefined : JSON.stringify([insert]), result}));
  }
} finally {
  rmSync(root, {recursive:true, force:true});
}
