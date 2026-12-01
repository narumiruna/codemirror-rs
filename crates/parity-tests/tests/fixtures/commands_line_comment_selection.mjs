// Capture pinned state commands without a browser or network fallback.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync, symlinkSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

// Positions are [one-based line, UTF-16 column].
const cases = [
    {name: 'toggle adds markers with mixed selection directions', command: 'toggleComment',
        source: 'head\r  😀é\rbeta\r\n  字x\n  tail\r  ωz\n', main: 3,
        ranges: [[[2, 2], [2, 2], -1], [[3, 4], [3, 0], 1],
            [[4, 2], [4, 4], 'undirectional'], [[5, 3], [5, 3], 1]]},
    {name: 'add maps carets before and at a single insertion', command: 'lineComment',
        source: 'before\r\n  😀\rafter', main: 1,
        ranges: [[[2, 0], [2, 0], 1], [[2, 2], [2, 2], -1]]},
    {name: 'add on a blank final line', command: 'lineComment', source: '😀\r\n',
        ranges: [[[2, 0], [2, 0], 1]]},
    {name: 'toggle removes and leaves implicit selection mapping', command: 'toggleLineComment',
        source: 'before\r  // 😀é\r\n// tail', main: 1,
        ranges: [[[2, 3], [2, 3], -1], [[3, 5], [3, 0], 1]]},
    {name: 'explicit add on an already commented line', command: 'lineComment',
        source: '  // 😀', ranges: [[[1, 2], [1, 2], 1]]},
    {name: 'read-only line', command: 'toggleComment', readOnly: true,
        source: '  😀', ranges: [[[1, 2], [1, 2], 1]]},
];

function snapshot(selection, source) {
    const {byteAt} = projectedOffsets(source);
    return {main: selection.mainIndex, ranges: selection.ranges.map(range => [
        byteAt(range.anchor), byteAt(range.head), range.assoc, range.goalColumn ?? null,
        range.bidiLevel, range.undirectional,
    ])};
}

assert.equal(process.argv.length, 3, 'usage: node commands_line_comment_selection.mjs <archive directory>');
const root = mkdtempSync(join(tmpdir(), 'cm-line-comment-selection.'));
const path = process.env.PATH;
try {
    symlinkSync('/usr/bin/tar', join(root, 'tar'));
    symlinkSync('/usr/bin/gzip', join(root, 'gzip'));
    process.env.PATH = root;
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {EditorState, EditorSelection, Transaction} = await load('@codemirror/state');
    const commands = await load('@codemirror/commands');
    for (const {name, command, source, ranges, main = 0, readOnly = false} of cases) {
        const doc = EditorState.create({doc: source}).doc;
        const {byteAt, units} = projectedOffsets(source);
        assert.equal(doc.length, units);
        const at = ([line, column]) => doc.line(line).from + column;
        const selection = EditorSelection.create(ranges.map(([anchor, head, assoc], index) =>
            assoc === 'undirectional' ? EditorSelection.undirectionalRange(at(anchor), at(head)) :
                EditorSelection.range(at(anchor), at(head), 42.5 + index, index + 2, assoc)), main);
        const state = EditorState.create({doc, selection, extensions: [
            EditorState.allowMultipleSelections.of(true), EditorState.readOnly.of(readOnly),
            EditorState.languageData.of(() => [{commentTokens: {line: '//'}}]),
        ]});
        let transaction;
        const handled = commands[command]({state, dispatch(tr) {
            assert.equal(transaction, undefined);
            transaction = tr;
        }});
        assert.equal(handled, !!transaction, name);
        const row = {name, command, source, readOnly, before: snapshot(state.selection, source), handled};
        if (transaction) {
            const edits = [];
            transaction.changes.iterChanges((from, to, _a, _b, insert) => {
                edits.push([byteAt(from), byteAt(to), insert.toString()]);
            }, true);
            const text = projectInput(source, transaction);
            Object.assign(row, {edits, text, explicitSelection: transaction.selection !== undefined,
                after: snapshot(transaction.state.selection, text),
                event: transaction.annotation(Transaction.userEvent) ?? null,
                scroll: transaction.scrollIntoView});
        }
        console.log(JSON.stringify(row));
    }
} finally {
    if (path === undefined) delete process.env.PATH;
    else process.env.PATH = path;
    rmSync(root, {recursive: true, force: true});
}
