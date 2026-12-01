// Replay state commands in Node. The caller supplies a PATH with tar and gzip, but no curl.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

// Positions are [line, UTF-16 column]. Raw insertions specify the native line-ending policy.
const cases = [
    {name: 'newline carets and reversed range with mixed endings', command: 'insertNewline',
        source: '😀x\r\néz\rlast\n', main: 1,
        ranges: [[[1, 2], [1, 2]], [[2, 1], [2, 0]], [[4, 0], [4, 0]]],
        inserts: ['\r\n', '\r', '\n']},
    {name: 'newline at read-only EOF still proposes a transaction', command: 'insertNewline',
        source: '前😀', readOnly: true, ranges: [[[1, 3], [1, 3]]], inserts: ['\n']},
    {name: 'tabs at carets', command: 'insertTab', source: '😀x\r\nété', main: 1,
        ranges: [[[1, 2], [1, 2]], [[2, 1], [2, 1]]], inserts: ['\t', '\t']},
    {name: 'read-only tabs at carets still propose a transaction', command: 'insertTab',
        source: 'a', readOnly: true, ranges: [[[1, 0], [1, 0]]], inserts: ['\t']},
    {name: 'tab with selection indents its line', command: 'insertTab',
        source: 'éx\n  next', ranges: [[[1, 1], [1, 0]]], inserts: ['  ']},
    {name: 'tab with read-only selection does not indent', command: 'insertTab',
        source: 'éx', readOnly: true, ranges: [[[1, 1], [1, 0]]]},
    {name: 'keep indentation does not set cursor association', command: 'insertNewlineKeepIndent',
        source: '  😀é\r\nlast', ranges: [[[1, 4], [1, 4]]], inserts: ['\r\n  ']},
    {name: 'split line keeps cursor before the inserted break', command: 'splitLine',
        source: 'a😀z', ranges: [[[1, 3], [1, 1]]], inserts: ['\n']},
];

function snapshot(selection, byteAt) {
    return {main: selection.mainIndex, ranges: selection.ranges.map(r => [
        byteAt(r.anchor), byteAt(r.head), r.assoc, r.goalColumn ?? null, r.bidiLevel,
    ])};
}

const normalize = text => text.replace(/\r\n?/g, '\n');
assert.equal(process.argv.length, 3, 'usage: node commands_insert_affinity.mjs <archive directory>');
const scratch = mkdtempSync(join(tmpdir(), 'cm-insert-affinity.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState, EditorSelection, Transaction} = await load('@codemirror/state');
    const commands = await load('@codemirror/commands');
    for (const {name, command, source, main = 0, readOnly = false, ranges, inserts = []} of cases) {
        const {units, byteAt} = projectedOffsets(source);
        const doc = EditorState.create({doc: source}).doc;
        assert.equal(doc.length, units);
        const at = ([line, column]) => doc.line(line).from + column;
        const selection = EditorSelection.create(ranges.map(([anchor, head], index) =>
            EditorSelection.range(at(anchor), at(head), index + 10.5, index + 1, 1)), main);
        const state = EditorState.create({doc, selection, extensions: [
            EditorState.allowMultipleSelections.of(true), EditorState.readOnly.of(readOnly),
        ]});
        let transaction;
        const handled = commands[command]({state, dispatch(tr) {
            assert.equal(transaction, undefined, name);
            transaction = tr;
        }});
        assert.equal(handled, !!transaction, name);
        const row = {name, command, source, readOnly, before: snapshot(state.selection, byteAt), handled};
        if (transaction) {
            const edits = [];
            transaction.changes.iterChanges((from, to, _a, _b, insert) => {
                const raw = inserts[edits.length];
                assert.equal(normalize(raw), insert.toString(), name);
                edits.push([byteAt(from), byteAt(to), raw]);
            }, true);
            assert.equal(edits.length, inserts.length, name);
            let bytes = Buffer.from(source);
            for (const [from, to, raw] of edits.slice().reverse())
                bytes = Buffer.concat([bytes.subarray(0, from), Buffer.from(raw), bytes.subarray(to)]);
            const text = bytes.toString();
            assert.equal(normalize(text), transaction.state.doc.toString(), name);
            Object.assign(row, {edits, text, after: snapshot(transaction.state.selection, projectedOffsets(text).byteAt),
                event: transaction.annotation(Transaction.userEvent), scroll: transaction.scrollIntoView});
        }
        console.log(JSON.stringify(row));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
