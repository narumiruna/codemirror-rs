// node crates/history/tests/fixtures/history_unit_breaks.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'cm-unit-breaks-'));
process.on('exit', () => rmSync(root, {recursive: true, force: true}));
const {load} = pinnedModules(resolve(process.argv[2]), root);
const {EditorState, Transaction} = await load('@codemirror/state');
const {history, historyField, isolateHistory, undo, redo} = await load('@codemirror/commands');
const fields = {history: historyField};
const extensions = [history(), EditorState.lineSeparator.of('\n')]; // CR is addressable content.
for (const create of [false, true]) {
    let state = EditorState.create({doc: create ? 'a\r\nz👾' : 'a\nz👾', extensions});
    function change(from, to, insert, head, record = true) {
        state = state.update({changes:{from,to,insert}, selection:{anchor:head},
            annotations: [isolateHistory.of('full'), Transaction.addToHistory.of(record)]}).state;
    }
    const run = cmd => cmd({state, dispatch: tr=>state = tr.state});
    change(0,1,'A',1);
    if (create) change(2,2,'Q',2); else change(1,1,'\r',2);
    for (const ch of 'pq') change(state.doc.length,state.doc.length,ch,2);
    assert(run(undo));
    const removed = state.doc.toString().indexOf('👾');
    change(removed,removed+2,'',2,false);
    // Begin the native replay with just this wire. Both lazy branches exist;
    // neither the removed scalar nor its UTF-8 width is in the history field.
    const wire = state.toJSON(fields);
    state = EditorState.fromJSON(wire,{extensions},fields);
    change(2,3,'',2,false); // Delete Q to form CRLF, or delete LF and keep CR.
    const steps = [{state:state.toJSON(fields)}];
    for (const command of ['undo','undo','undo','undo','redo','redo','redo','redo','redo']) {
        const handled = run(command === 'undo' ? undo : redo);
        steps.push({command, handled, state:state.toJSON(fields)});
    }
    console.log(JSON.stringify({wire, steps}));
}
