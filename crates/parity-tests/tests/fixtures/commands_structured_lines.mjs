// Replay with Node.js and the local SHA-512 archive root. JSONL goes to stdout.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync, symlinkSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

// Selection endpoints use [one-based line, UTF-16 column] in the explicit Text.
const cases = [
    {name: 'custom separator keeps a single line with content LF and CRLF', separator: '||',
        lines: ['🐙\r', '中\nembedded\r\nraw', 'tail', 'last'], ranges: [[[2, 0]], [[2, 11]]], main: 1},
    {name: 'CRLF separator is stored as LF, separate from content CR', separator: '\r\n',
        lines: ['zero', '猫\nword\r', '🐙\nend', 'tail'], ranges: [[[2, 7], [2, 2]]]},
    {name: 'non-LF separator reparses the internal LF of a copied block as content', separator: '||',
        lines: ['pre', '🐙\nX\r', '猫', 'neighbor', 'last'], ranges: [[[4, 0], [2, 2]]]},
    {name: 'explicit LF keeps content CR and reparses embedded LF', separator: '\n',
        lines: ['first\npart', '🐙\r', 'café\nlast', 'tail'], ranges: [[[3, 0], [2, 2]]]},
    {name: 'default parsing folds CRLF and move uses the old neighbor width', separator: null,
        lines: ['多\r\nx', '猫\nend\r', '葡\r\nz', 'after'], ranges: [[[2, 2]]]},
    {name: 'empty separator uses default parsing at end of document', separator: '',
        lines: ['left', 'to copy\r'], ranges: [[[2, 0]]]},
    {name: 'literal configured separator is reparsed inside the inserted line', separator: '💡',
        lines: ['before💡one', 'ascii💡content', 'after💡two', 'tail'], ranges: [[[2, 0]]]},
    {name: 'default LF splices preserve a whole copied block', separator: null,
        lines: ['first', '🐙', '中', 'tail'], ranges: [[[3, 1], [2, 0]]]},
    {name: 'width-changing move shifts the pinned offsets of later blocks', separator: null,
        lines: ['a', 'b\r\nc', 'zero', '猫 word', 'd', 'last'], ranges: [[[1, 1]], [[4, 3]]]},
];

function byteAt(doc, at) {
    const source = doc.toString();
    const head = source.slice(0, at);
    assert.ok(at >= 0 && at <= source.length && !/[\uD800-\uDBFF]$/.test(head), `unrepresentable offset: ${at}`);
    return Buffer.byteLength(head, 'utf8');
}

function snapshot(state) {
    const {doc, selection} = state;
    return {source: doc.toString(), lines: doc.toJSON(), output: state.sliceDoc(), main: selection.mainIndex,
        ranges: selection.ranges.map(r => [byteAt(doc, r.anchor), byteAt(doc, r.head), r.assoc,
            r.goalColumn ?? null, r.bidiLevel, r.undirectional])};
}

assert.equal(process.argv.length, 3, 'usage: node commands_structured_lines.mjs <archive directory>');
const root = mkdtempSync(join(tmpdir(), 'cm-structured-lines.'));
const archives = resolve(process.argv[2]);
try {
    // pinnedModules can otherwise fetch missing archives. Do not expose curl.
    symlinkSync('/usr/bin/tar', join(root, 'tar'));
    symlinkSync('/usr/bin/gzip', join(root, 'gzip'));
    process.env.PATH = root;
    const {load} = pinnedModules(archives, root);
    const {EditorState, EditorSelection, Text, Transaction} = await load('@codemirror/state');
    const commands = await load('@codemirror/commands');
    for (const {name, separator, lines, ranges, main = 0} of cases) {
        const doc = Text.of(lines);
        const at = ([line, col]) => {
            const row = doc.line(line);
            assert.ok(col >= 0 && col <= row.length);
            return row.from + col;
        };
        const selection = EditorSelection.create(ranges.map(([a, h = a]) =>
            EditorSelection.range(at(a), at(h), 42.5, 2, -1)), main);
        for (const command of ['copyLineUp', 'copyLineDown', 'moveLineUp', 'moveLineDown']) {
            let state = EditorState.create({doc, selection, extensions: [commands.history(),
                EditorState.allowMultipleSelections.of(true),
                separator === null ? [] : EditorState.lineSeparator.of(separator),
            ]});
            const row = {name, separator, command, before: snapshot(state)};
            const target = {get state() { return state; }, dispatch(tr) { state = tr.state; }};
            row.handled = commands[command]({state, dispatch(tr) {
                const edits = [];
                tr.changes.iterChanges((from, to, _newFrom, _newTo, insert) => {
                    edits.push([byteAt(doc, from), byteAt(doc, to), insert.toJSON()]);
                }, true);
                Object.assign(row, {edits, event: tr.annotation(Transaction.userEvent), scroll: tr.scrollIntoView});
                target.dispatch(tr);
            }});
            if (row.handled) {
                row.after = snapshot(state);
                assert.ok(commands.undo(target));
                row.undo = snapshot(state);
                assert.deepEqual(row.undo, row.before);
            }
            console.log(JSON.stringify(row));
        }
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
