// Capture pinned state commands without a browser or network fallback.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync, symlinkSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

// Positions are [one-based line, UTF-16 column]. Raw insertions keep the
// crossed separator as native policy; their normalized text must match JS.
const cases = [
    {name: 'blocked top with a backward range ending at a line start', direction: 'up',
        source: '前\r\n邻\r😀x\r\n後', ranges: [[[1, 1]], [[4, 0], [3, 0]]], inserts: ['\r邻']},
    {name: 'blocked bottom with two carets moving together', direction: 'down',
        source: 'top\n😀x\r\n邻\rskip\n尾', ranges: [[[2, 0]], [[2, 2]], [[5, 1]]], inserts: ['邻\r\n']},
    {name: 'primary index remains valid after dropping the top range', direction: 'up',
        source: 'a\nb\nc\nd\ne\nf', ranges: [[[1, 0]], [[3, 1]], [[5, 1]]], main: 1, inserts: ['\nb', '\nd']},
    {name: 'blocked bottom was primary and its index no longer exists', direction: 'down',
        source: 'a\nb\nc\nd\ne\nf', ranges: [[[1, 0]], [[3, 1]], [[6, 1]]], main: 2, inserts: ['b\n', 'd\n']},
    {name: 'all ranges blocked at the top', direction: 'up',
        source: 'a\nb\nc', ranges: [[[1, 1]], [[2, 1]]], main: 1},
    {name: 'all ranges blocked at the bottom', direction: 'down',
        source: 'a\nb\nc\n', ranges: [[[3, 1]], [[4, 0]]], main: 1},
    {name: 'read-only state with a moveable block', direction: 'up',
        source: 'a\nb\nc', ranges: [[[1, 1]], [[3, 1]]], readOnly: true},
];

const normalize = source => source.replace(/\r\n?/g, '\n');
const selectionAt = (selection, byteAt) => ({main: selection.mainIndex,
    hasMain: selection.main !== undefined,
    ranges: selection.ranges.map(r => [byteAt(r.anchor), byteAt(r.head), r.assoc,
        r.goalColumn ?? null, r.bidiLevel, r.undirectional])});

function projectMove(source, transaction, rawInserts) {
    const {byteAt} = projectedOffsets(source);
    const edits = [];
    let inserted = 0;
    transaction.changes.iterChanges((from, to, _a, _b, insert) => {
        const raw = insert.length ? rawInserts[inserted++] : '';
        assert.equal(normalize(raw), insert.toString());
        edits.push([byteAt(from), byteAt(to), raw]);
    }, true);
    assert.equal(inserted, rawInserts.length);
    let output = Buffer.from(source);
    for (const [from, to, raw] of edits.slice().reverse())
        output = Buffer.concat([output.subarray(0, from), Buffer.from(raw), output.subarray(to)]);
    const text = output.toString();
    assert.equal(normalize(text), transaction.newDoc.toString());
    return {edits, text};
}

assert.equal(process.argv.length, 3, 'usage: node commands_move_line.mjs <archive directory>');
const root = mkdtempSync(join(tmpdir(), 'cm-move-line.'));
const path = process.env.PATH;
try {
    symlinkSync('/usr/bin/tar', join(root, 'tar'));
    symlinkSync('/usr/bin/gzip', join(root, 'gzip'));
    process.env.PATH = root;
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {EditorState, EditorSelection, Transaction} = await load('@codemirror/state');
    const {moveLineUp, moveLineDown} = await load('@codemirror/commands');
    for (const {name, direction, source, ranges, main = 0, readOnly = false, inserts} of cases) {
        const {byteAt, units} = projectedOffsets(source);
        const doc = EditorState.create({doc: source}).doc;
        assert.equal(doc.length, units);
        const at = ([line, column]) => doc.line(line).from + column;
        const selection = EditorSelection.create(ranges.map(([a, h]) =>
            EditorSelection.range(at(a), at(h ?? a), h ? undefined : 42, 2, -1)), main);
        const state = EditorState.create({doc, selection, extensions: [
            EditorState.allowMultipleSelections.of(true), EditorState.readOnly.of(readOnly),
        ]});
        const command = direction === 'up' ? moveLineUp : moveLineDown;
        let transaction;
        const handled = command({state, dispatch(tr) {
            assert.equal(transaction, undefined);
            transaction = tr;
        }});
        assert.equal(handled, !!transaction, name);
        const row = {name, direction, source, readOnly, before: selectionAt(state.selection, byteAt), handled};
        if (handled) {
            const {edits, text} = projectMove(source, transaction, inserts);
            assert.equal(transaction.newSelection, transaction.state.selection);
            Object.assign(row, {edits, text, after: selectionAt(transaction.newSelection, projectedOffsets(text).byteAt),
                event: transaction.annotation(Transaction.userEvent), scroll: transaction.scrollIntoView});
        }
        console.log(JSON.stringify(row));
    }
} finally {
    if (path === undefined) delete process.env.PATH;
    else process.env.PATH = path;
    rmSync(root, {recursive: true, force: true});
}
