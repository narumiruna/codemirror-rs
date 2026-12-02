// node crates/language/tests/fixtures/stream_viewport_tail.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'codemirror-stream-tail.'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), scratch);
    assert.equal(pins.get('@codemirror/language').version, '6.13.1');
    const {EditorState} = await load('@codemirror/state');
    const {ParseContext, StreamLanguage} = await load('@codemirror/language');
    const calls = [];
    const language = StreamLanguage.define({
        startState(unit) {
            calls.push(['start', unit]);
            return {lines: 0};
        },
        copyState(state) {
            calls.push(['copy', state.lines]);
            return {...state};
        },
        blankLine(state) { calls.push(['blank', state.lines++]); },
        token(stream, state) {
            calls.push(['token', state.lines, stream.string.codePointAt(0)]);
            stream.skipToEnd();
            return ++state.lines % 2 ? 'keyword' : 'string';
        },
    });
    const parts = [
        ['😀' + 'a'.repeat(509) + '\r', 1],
        ['b\r\n\r', 1],
        ['本😀' + 'x'.repeat(121) + '\r\n', 29],
        ['tail', 1],
    ];
    const source = parts.map(([part, count]) => part.repeat(count)).join('');
    const insert = '😀new\r\n\r\nmore';
    const state = EditorState.create({doc: source});
    const tail = state.doc.length - 'tail'.length;
    const tr = state.update({changes: {from: tail, to: state.doc.length, insert}});
    const edited = source.slice(0, -'tail'.length) + insert;
    function byteOffsets(raw, doc) {
        const offsets = [0];
        let units = 0, bytes = 0;
        for (const part of raw.match(/\r\n|[\s\S]/gu)) {
            units += part === '\r\n' ? 1 : part.length;
            offsets[units] = bytes += Buffer.byteLength(part);
        }
        assert.equal(units, doc.length);
        return at => {
            assert.notEqual(offsets[at], undefined);
            return offsets[at];
        };
    }
    const oldByte = byteOffsets(source, state.doc), newByte = byteOffsets(edited, tr.state.doc);
    function summary(tree, byte) {
        const tokens = [];
        tree.iterate({enter(node) {
            if (node.name === 'keyword' || node.name === 'string')
                tokens.push([byte(node.from), byte(node.to), node.name]);
        }});
        return {end: byte(tree.length), tokens};
    }
    const upto = 3000;
    const context = ParseContext.create(language.parser, state, {from: 0, to: upto});
    assert.equal(context.work(() => false, upto), true);
    const initial = summary(context.tree, oldByte), initialCalls = calls.splice(0);
    assert.ok(initial.end < oldByte(tail));
    const next = context.changes(tr.changes, tr.state);
    assert.equal(next.fragments[0].openEnd, true);
    assert.equal(next.work(() => false, upto), true);
    const accepted = summary(next.tree, newByte), editCalls = calls.splice(0);
    assert.deepEqual(accepted, initial);
    // An open fragment resumes at the last checkpoint at least 25 units
    // before its end. Only the last chunk is visited again, not the prefix.
    assert.equal(editCalls[0][0], 'copy');
    assert.ok(editCalls[0][1] > 0);
    assert.deepEqual(editCalls, initialCalls.slice(initialCalls.findLastIndex(
        call => call[0] === 'copy' && call[1] === editCalls[0][1])));

    assert.equal(next.updateViewport({from: 0, to: tr.state.doc.length}), false);
    assert.equal(next.work(() => false), true);
    const complete = summary(next.tree, newByte), finishCalls = calls.splice(0);
    assert.equal(complete.end, Buffer.byteLength(edited));
    assert.deepEqual(complete.tokens.slice(0, initial.tokens.length), initial.tokens);
    assert.deepEqual(finishCalls.slice(0, editCalls.length - 1), editCalls.slice(0, -1));

    console.log(JSON.stringify({parts, insert, at: oldByte(tail), initial, accepted, complete,
        initialCalls, editCalls, finishCalls}));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
