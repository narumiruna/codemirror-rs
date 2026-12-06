// node crates/state/tests/fixtures/utf16_slice_doc.mjs <archive-root>
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-utf16-slice.'));
try {
  const {load} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
  const {Text, EditorState} = await load('@codemirror/state');
  const H = '\ud83d', L = '\ude00';
  const units = text => Array.from({length:text.length}, (_, i) => text.charCodeAt(i));
  for (const [name, lines, separator, override] of [
    ['default writes LF and retains raw CRLF content', ['A😀\r\n','',H], '', ''],
    ['configured low unit pairs across a line seam only on output', [H,'','A'+L], L, '\r\n'],
    ['custom multi-unit sequence is not a position width', [H+'\n',L+'\r'], '::', H+'x'],
    ['empty document never emits a separator', [''], H, '::'],
  ]) {
    const doc = Text.of(lines);
    const state = EditorState.create({doc,extensions:EditorState.lineSeparator.of(separator)});
    const probes = [];
    for (let from=0; from<=doc.length; from++)
      for (let to=from; to<=doc.length; to++)
        probes.push([from,to,units(state.sliceDoc(from,to)),units(doc.sliceString(from,to,override))]);
    const clipped = [[-3,-1],[-2,2],[1,-1],[-4,doc.length+3],[doc.length+1,doc.length+4],
      [doc.length-1,doc.length+5],[doc.length,0],[2,1]]
      .map(([from,to]) => [from,to,units(state.sliceDoc(from,to))]);
    console.log(JSON.stringify({name,lines:lines.map(units),separator:units(separator),
      override:units(override),lineBreak:units(state.lineBreak),wire:JSON.stringify(state.toJSON()),probes,clipped}));
  }
} finally {
  rmSync(root,{recursive:true,force:true});
}
