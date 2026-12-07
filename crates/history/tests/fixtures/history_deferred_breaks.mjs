// node crates/history/tests/fixtures/history_deferred_breaks.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'cm-deferred-breaks-'));
process.on('exit', () => rmSync(root, {recursive: true, force: true}));
const {load} = pinnedModules(resolve(process.argv[2]), root);
const {Text, EditorState, Transaction} = await load('@codemirror/state');
const {history, historyField, isolateHistory, undo, redo} = await load('@codemirror/commands');
const fields = {history: historyField};
const lines = raw => raw.replaceAll('\r\n', '\n').split('\n');
for (const [seam, from, to, insert, logicalTo, logicalInsert] of [
    ['\r\n', 2, 3, '', 3, ['','']],       // Delete CR only.
    ['\r\n', 3, 4, '', 3, ['\r']],        // Delete LF only.
    ['\r\n', 3, 3, 'q', 3, ['\rq','']],  // Insert inside a raw ending.
    ['\n', 2, 2, '\r', 3, ['','']],       // New CR and unchanged LF.
    ['\rQ\n', 3, 4, '', 5, ['','']],     // Two unchanged sides form a break.
]) {
    const source = 'ax' + seam + 'y:👾:z\r\n';
    let state = EditorState.create({doc: Text.of(lines(source)), extensions: history()});
    const update = spec => state = state.update(spec).state;
    const replay = cmd => assert(cmd({state, dispatch: tr => state = tr.state}));
    const snapshot = () => ({lines: state.doc.toJSON(), selection: state.selection.toJSON(), history: state.toJSON(fields).history});
    for (const ch of 'ABCD') update({changes: {from: 0, to: 1, insert: ch}, annotations: isolateHistory.of('full')});
    replay(undo); replay(undo);
    // The persisted maps retain the width of this removed scalar, not its bytes.
    const at = state.doc.toString().indexOf('👾');
    const annotations = Transaction.addToHistory.of(false);
    update({changes: {from: at, to: at+2}, annotations});
    const checkpoint = snapshot();
    update({changes: {from: 2, to: logicalTo, insert: Text.of(logicalInsert)}, annotations});
    const steps = [snapshot()];
    for (const cmd of [undo, undo, redo, redo, redo, redo, undo, undo]) {
        replay(cmd);
        steps.push(snapshot());
    }
    console.log(JSON.stringify({source, from, to, insert, checkpoint, steps}));
}
