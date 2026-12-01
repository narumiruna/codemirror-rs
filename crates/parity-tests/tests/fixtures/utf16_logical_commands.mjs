// node crates/parity-tests/tests/fixtures/utf16_logical_commands.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(),'codemirror-utf16-logical-command.'));
try {
  const {load} = pinnedModules(resolve(process.argv[2]), root);
  const {Text, EditorState, EditorSelection} = await load('@codemirror/state');
  const {cursorCharForwardLogical, cursorCharBackwardLogical, selectCharForwardLogical, selectCharBackwardLogical} = await load('@codemirror/commands');
  const H = '\ud83d', L = '\ude00';
  const units = str => Array.from({length:str.length},(_,i)=>str.charCodeAt(i));
  const show = s => ({main:s.mainIndex,ranges:s.ranges.map(r=>[r.anchor,r.head,r.assoc,r.undirectional,r.bidiLevel,r.goalColumn??null])});
  const cases = [
    ['start inside a pair from either side', ['A😀B'], [[2,2]], 0],
    ['literal CRLF and lone units are not stored breaks', [H+'\r\n', '', L+'x'], [[3,3]], 0],
    ['inside a combining sequence and ZWJ ligature', ['a\u0300\u0301👩‍💻b'], [[2,2],[5,5]], 1],
    ['regional indicator run before and within a pair', ['🇫🇮🇳🇿🇨'], [[3,3],[6,6]], 0],
    ['logical order in RTL text', ['א😀ב'], [[2,2],[4,4]], 1],
    ['collapse a reversed range and extend an undirectional range', ['🦀abc', 'x'], [[3,1],[4,5,true]], 1],
    ['start and end no-op association is command-specific', [H, L], [[0,0],[3,3]], 0],
    ['pre-existing goal and association can change at the edge', [H], [[1,1,false,4,-1]], 0],
    ['empty document', [''], [[0,0]], 0],
  ];
  for (const [name,lines,ranges,main] of cases) {
    const doc = Text.of(lines);
    const selection = EditorSelection.create(ranges.map(([a,b,undirected,goal,assoc])=>undirected
      ? EditorSelection.undirectionalRange(a,b) : EditorSelection.range(a,b,goal,undefined,assoc)),main);
    const state = EditorState.create({doc,selection,extensions:EditorState.allowMultipleSelections.of(true)});
    const steps = [];
    for (const [command, direction, extend] of [
      [cursorCharForwardLogical,1,false],[cursorCharBackwardLogical,-1,false],
      [selectCharForwardLogical,1,true],[selectCharBackwardLogical,-1,true],
    ]) {
      let dispatch = null;
      const handled = command({state,dispatch(tr) {
        assert.equal(tr.isUserEvent('select'),true);
        assert.equal(tr.changes.empty,true);
        dispatch = {selection:show(tr.state.selection), scroll:tr.scrollIntoView, changes:JSON.stringify(tr.changes.toJSON())};
      }});
      assert.equal(handled,dispatch!==null);
      steps.push({direction,extend,dispatch});
    }
    console.log(JSON.stringify({name,lines:lines.map(units),ranges,main,steps}));
  }
} finally {
  rmSync(root,{recursive:true,force:true});
}
