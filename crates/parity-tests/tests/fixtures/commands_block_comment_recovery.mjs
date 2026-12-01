// Replay stock block-comment commands using SHA-512-pinned archives only.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync, symlinkSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const c = {open: '/*', close: '*/'};
const html = {open: '<!--', close: '-->'};
// Positions are [one-based line, UTF-16 column].
const cases = [
    {name: 'whole empty C comment', command: 'toggleBlockComment', block: c,
        source: 'prefix /**/ suffix', ranges: [[[1, 7], [1, 11]]]},
    {name: 'explicit uncomment of shared slash', command: 'blockUncomment', block: c,
        source: '😀 /*/ tail', ranges: [[[1, 6], [1, 3]]]},
    {name: 'explicit comment leaves shared slash alone', command: 'blockComment', block: c,
        source: '/*/', ranges: [[[1, 0], [1, 3]]]},
    {name: 'line fallback removes shared HTML hyphen', command: 'toggleComment', block: html,
        source: '😀\r  <!--->\r\n  tail', ranges: [[[2, 4], [2, 4]]]},
    {name: 'all selections have markers', command: 'toggleBlockComment', block: c, main: 1,
        source: '/*/ 字\r\n/* body */', ranges: [[[1, 0], [1, 3]], [[2, 3], [2, 7]]]},
    {name: 'wrap an unmarked selection but not the shared slash', command: 'toggleBlockComment',
        block: c, main: 1, source: '/*/\r élan', ranges: [[[1, 0], [1, 3]], [[2, 1], [2, 5]]]},
    {name: 'a selection missing the final slash is not commented', command: 'toggleBlockComment',
        block: c, source: '/*/', ranges: [[[1, 0], [1, 2]]]},
    {name: 'read-only shared slash', command: 'toggleBlockComment', readOnly: true,
        block: c, source: '/*/', ranges: [[[1, 0], [1, 3]]]},
];

function selectionSnapshot(selection, source) {
    const {byteAt} = projectedOffsets(source);
    return {main: selection.mainIndex, ranges: selection.ranges.map(({anchor, head}) =>
        [byteAt(anchor), byteAt(head)])};
}

assert.equal(process.argv.length, 3, 'usage: node commands_block_comment_recovery.mjs <archive directory>');
const root = mkdtempSync(join(tmpdir(), 'cm-block-comment-recovery.'));
const path = process.env.PATH;
try {
    symlinkSync('/usr/bin/tar', join(root, 'tar'));
    symlinkSync('/usr/bin/gzip', join(root, 'gzip'));
    process.env.PATH = root; // No curl or other downloader is on PATH.
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {EditorState, EditorSelection, Transaction} = await load('@codemirror/state');
    const commands = await load('@codemirror/commands');
    for (const {name, command, block, source, ranges, main = 0, readOnly = false} of cases) {
        const doc = EditorState.create({doc: source}).doc;
        const {byteAt, units} = projectedOffsets(source);
        assert.equal(doc.length, units);
        const at = ([line, column]) => doc.line(line).from + column;
        const selection = EditorSelection.create(ranges.map(([anchor, head]) =>
            EditorSelection.range(at(anchor), at(head))), main);
        const state = EditorState.create({doc, selection, extensions: [
            EditorState.allowMultipleSelections.of(true), EditorState.readOnly.of(readOnly),
            EditorState.languageData.of(() => [{commentTokens: {block}}]),
        ]});
        let transaction;
        const handled = commands[command]({state, dispatch(tr) {
            assert.equal(transaction, undefined);
            transaction = tr;
        }});
        assert.equal(handled, !!transaction, name);
        const row = {name, command, block, source, readOnly, before: selectionSnapshot(selection, source), handled};
        if (transaction) {
            const edits = [];
            transaction.changes.iterChanges((from, to, _a, _b, insert) => {
                edits.push([byteAt(from), byteAt(to), insert.toString()]);
            });
            const text = projectInput(source, transaction);
            Object.assign(row, {edits, text, after: selectionSnapshot(transaction.state.selection, text),
                explicitSelection: transaction.selection !== undefined,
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
