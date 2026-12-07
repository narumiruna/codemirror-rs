// Run from the repository root: node crates/history/tests/fixtures/history_raw_breaks.mjs [archive-root]
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'history-raw-breaks-'));
process.on('exit', () => rmSync(root, {recursive: true, force: true}));
const {load, pins} = pinnedModules(resolve(process.argv[2] ?? '.'), root);
assert.equal(pins.get('@codemirror/state').version, '6.7.6');
assert.equal(pins.get('@codemirror/commands').version, '6.11.2');
const {Text, EditorState, EditorSelection} = await load('@codemirror/state');
const {history, historyField, undo, redo} = await load('@codemirror/commands');

// A raw native LF is a line boundary; a lone CR is content. The pin has no
// position between raw CR and LF. Give it the corresponding whole-break edit.
const lines = raw => raw.replaceAll('\r\n', '\n').split('\n');
for (const [name, source, bytes, logical] of [
    ['insert CR before LF', 'x\nz', [[1, 1, '\r']], [[1, 2, ['', '']]]],
    ['remove CR half', 'x\r\nz', [[1, 2, '']], [[1, 2, ['', '']]]],
    ['remove LF half', 'x\r\nz', [[2, 3, '']], [[1, 2, ['\r']]]],
    ['insert between CR and LF', 'x\r\nz', [[2, 2, 'Q']], [[1, 2, ['\rQ', '']]]],
    ['delete between CR and LF', 'x\rQ\nz', [[2, 3, '']], [[1, 4, ['', '']]]],
    ['adjacent replacements form one break', 'xABz', [[1, 2, '\r'], [2, 3, '\n']], [[1, 3, ['', '']]]],
    ['keep unrelated sections and trailing raw break', '😀x\r\nq-z\r\n', [[6, 6, 'Q'], [8, 9, '+']],
        [[3, 4, ['\rQ', '']], [5, 6, ['+']]]],
]) {
    let target = Buffer.from(source);
    for (const [from, to, insert] of bytes.toReversed())
        target = Buffer.concat([target.subarray(0, from), Buffer.from(insert), target.subarray(to)]);
    target = target.toString();
    const doc = Text.of(lines(source));
    let state = EditorState.create({doc, selection: EditorSelection.single(doc.length, 0), extensions: history()});
    state = state.update({changes: logical.map(([from, to, insert]) => ({from, to, insert: Text.of(insert)}))}).state;
    assert.deepEqual(state.doc.toJSON(), lines(target), name);
    const snapshot = () => ({lines: state.doc.toJSON(), selection: state.selection.toJSON(), history: state.toJSON({history: historyField}).history});
    const steps = [snapshot()];
    for (const command of [undo, redo, undo, redo]) {
        assert(command({state, dispatch: tr => { state = tr.state; }}));
        steps.push(snapshot());
    }
    console.log(JSON.stringify({name, source, target, bytes, steps}));
}
