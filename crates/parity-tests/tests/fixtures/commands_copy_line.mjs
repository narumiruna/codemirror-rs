// Capture the pinned state commands without a browser.
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

// Positions are [one-based line, UTF-16 column]. Raw insertions are the native
// policy for these cases: keep copied breaks and use the local separator.
const cases = [
    {name: 'carets at both copy boundaries', source: '前\r😀x\r\n後\nlast', main: 1,
        ranges: [[[2, 0], [2, 0], -1, 27, 1], [[2, 3], [2, 3], 1, 35, 2]],
        up: ['\r\n😀x'], down: ['😀x\r\n']},
    {name: 'backward and undirectional ranges in separate blocks', source: 'a\r😀bc\r\nskip\néz\r後', main: 1,
        ranges: [[[3, 0], [2, 0], -1, 19, 4], [[4, 0], [4, 1], 'undirectional']],
        up: ['\r\n😀bc', '\réz'], down: ['😀bc\r\n', 'éz\r']},
    {name: 'copied block keeps both internal separators', source: 'one\rtwo\r\n三\nend',
        ranges: [[[3, 1], [1, 0], 1, 25, 3]],
        up: ['\none\rtwo\r\n三'], down: ['one\rtwo\r\n三\n']},
    {name: 'empty line at the document end', source: '😀\r\n',
        ranges: [[[2, 0], [2, 0], 1, 42, 2]], up: ['\r\n'], down: ['\r\n']},
    {name: 'filter vetoes line copy', source: 'a\nb\nc', veto: true,
        ranges: [[[2, 0], [2, 0], -1, 29, 3]], up: ['\nb'], down: ['b\n']},
    {name: 'read-only line copy does not dispatch', source: 'a\r\nb', readOnly: true,
        ranges: [[[2, 0], [2, 0], 1, 38, 1]]},
];

const normalize = source => source.replace(/\r\n?/g, '\n');
const selectionAt = (selection, toByte) => ({main: selection.mainIndex,
    ranges: selection.ranges.map(r => [toByte(r.anchor), toByte(r.head), r.assoc,
        r.goalColumn ?? null, r.bidiLevel, r.undirectional])});

function projectCopy(source, draft, rawInserts) {
    const {byteAt} = projectedOffsets(source);
    const edits = [];
    draft.changes.iterChanges((from, to, _a, _b, insert) => {
        assert.equal(from, to);
        const raw = rawInserts[edits.length];
        assert.equal(normalize(raw), insert.toString());
        edits.push([byteAt(from), byteAt(to), raw]);
    }, true);
    assert.equal(edits.length, rawInserts.length);
    let output = Buffer.from(source);
    for (const [from, to, raw] of edits.slice().reverse())
        output = Buffer.concat([output.subarray(0, from), Buffer.from(raw), output.subarray(to)]);
    const text = output.toString();
    assert.equal(normalize(text), draft.newDoc.toString());
    return {edits, text};
}

assert.equal(process.argv.length, 3, 'usage: node commands_copy_line.mjs <archive directory>');
const scratch = mkdtempSync(join(realpathSync(tmpdir()), 'cm-copy-line.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState, EditorSelection, Transaction} = await load('@codemirror/state');
    const {copyLineUp, copyLineDown} = await load('@codemirror/commands');
    for (const {name, source, ranges, main = 0, up, down, veto = false, readOnly = false} of cases) {
        const {byteAt, units} = projectedOffsets(source);
        const doc = EditorState.create({doc: source}).doc;
        assert.equal(doc.length, units);
        const at = ([line, col]) => doc.line(line).from + col;
        const selection = EditorSelection.create(ranges.map(([a, h, assoc, goal, level]) =>
            assoc === 'undirectional' ? EditorSelection.undirectionalRange(at(a), at(h))
                : EditorSelection.range(at(a), at(h), goal, level, assoc)), main);
        for (const [direction, command, rawInserts] of [['up', copyLineUp, up], ['down', copyLineDown, down]]) {
            let draft, accepted;
            const state = EditorState.create({doc, selection, extensions: [
                EditorState.allowMultipleSelections.of(true), EditorState.readOnly.of(readOnly),
                EditorState.transactionFilter.of(tr => {
                    assert.equal(draft, undefined);
                    draft = tr;
                    return veto ? [] : tr;
                }),
            ]});
            const handled = command({state, dispatch(tr) {
                assert.equal(accepted, undefined);
                accepted = tr;
            }});
            assert.equal(handled, !!draft, name);
            assert.equal(handled, !!accepted, name);
            const row = {name, direction, source, readOnly, veto, before: selectionAt(state.selection, byteAt), handled};
            if (handled) {
                const {edits, text} = projectCopy(source, draft, rawInserts);
                const acceptedText = veto ? source : text;
                assert.equal(normalize(acceptedText), accepted.state.doc.toString());
                Object.assign(row, {edits, text, after: selectionAt(draft.newSelection, projectedOffsets(text).byteAt),
                    event: draft.annotation(Transaction.userEvent), scroll: draft.scrollIntoView,
                    acceptedText, accepted: selectionAt(accepted.state.selection, projectedOffsets(acceptedText).byteAt)});
            }
            console.log(JSON.stringify(row));
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
