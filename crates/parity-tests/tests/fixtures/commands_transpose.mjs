// Run with Node and a directory of SHA-512-pinned npm archives.
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const cases = [
    {name: 'Hangul Jamo are separate stock clusters', marked: '가§😀\r\n終'},
    {name: 'non-emoji joiner on the left', marked: 'a\u200db§😀\r\n猫'},
    {name: 'non-emoji joiner on the right', marked: '猫\r\n😀§a\u200dbz'},
    {name: 'caret inside an extending cluster', marked: 'éa§\u0301x\r\n'},
    {name: 'combining mark and emoji joiner sequence', marked: 'e\u0301§👩‍💻z\r\n猫'},
    {name: 'paired and unpaired regional indicators', marked: '🇨🇦§🇩猫\r\n'},
    {name: 'before CRLF with leading mark on the next line', marked: '猫§\r\n\u0301😀'},
    {name: 'after CRLF before a leading mark', marked: '猫\r\n§\u0301😀'},
    {name: 'CRLF at a blank line', marked: '猫\r\n§\r\n😀', replay: true},
    {name: 'projected lone CR before a leading mark', marked: '猫§\r\u0301😀\r\n終'},
    {name: 'adjacent independent transpositions', marked: 'a§é😀§猫\r\n', main: 1},
    {name: 'overlapping transpositions', marked: 'é§😀§猫\r\n終', main: 1},
    {name: 'identical combining clusters still produce an undoable edit', marked: 'e\u0301§e\u0301z', replay: true},
    {name: 'keep an identical swap alongside a different swap', marked: '😀§😀\r\né§猫', main: 1, replay: true},
    {name: 'skip a reversed range and the document edges', marked: '§é§𐐷§a\r\n猫§x§',
        ranges: [[0, 0], [2, 1], [3, 3], [4, 4]], main: 1},
    {name: 'no eligible carets', marked: '§é§😀§猫§', ranges: [[0, 0], [2, 1], [3, 3]], main: 1},
    {name: 'empty document', marked: '§'},
    {name: 'read-only state', marked: '😀§猫\r\né', readOnly: true},
];

assert.equal(process.argv.length, 3, 'usage: node commands_transpose.mjs <archive directory>');
const scratch = mkdtempSync(join(realpathSync(tmpdir()), 'commands-transpose.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState, EditorSelection, Transaction} = await load('@codemirror/state');
    const {transposeChars, history, undo, redo, undoDepth, redoDepth} = await load('@codemirror/commands');
    const normalize = source => source.replace(/\r\n?/g, '\n');
    const rangesAt = (selection, byteAt) => selection.ranges.map(range => [range.anchor, range.head].map(byteAt));
    for (const {name, marked, ranges, main = 0, readOnly = false, replay = false} of cases) {
        let units = 0;
        const marks = [];
        const source = marked.split('§').map((part, i) => {
            if (i) marks.push(units);
            units += normalize(part).length;
            return part;
        }).join('');
        const mixed = /\r(?!\n)/u.test(source);
        const ending = source.includes('\r\n') ? '\r\n' : '\n';
        const state = EditorState.create({doc: source,
            selection: EditorSelection.create((ranges ?? marks.map((_, i) => [i, i]))
                .map(([a, h]) => EditorSelection.range(marks[a], marks[h])), main),
            extensions: [EditorState.allowMultipleSelections.of(true), EditorState.readOnly.of(readOnly),
                ...(mixed ? [] : [EditorState.lineSeparator.of(ending)]), ...(replay ? [history()] : [])]});
        assert.equal(state.doc.toString(), normalize(source));
        const {byteAt} = projectedOffsets(source);
        let tr;
        const handled = transposeChars({state, dispatch(value) {
            assert.equal(tr, undefined);
            tr = value;
        }});
        assert.equal(handled, tr !== undefined);
        const row = {name, source, before: rangesAt(state.selection, byteAt), main, readOnly, handled};
        if (tr) {
            const changes = [];
            const raw = Buffer.from(source);
            tr.changes.iterChanges((from, to, newFrom, newTo, insert) => {
                const start = byteAt(from), end = byteAt(to);
                let text;
                if (mixed) {
                    // The pinned document normalizes all breaks to LF. Recover the
                    // original bytes of the two swapped pieces for this single caret.
                    assert.equal(state.selection.ranges.length, 1);
                    const at = byteAt(state.selection.main.head);
                    assert.ok(start < at && at < end);
                    text = Buffer.concat([raw.subarray(at, end), raw.subarray(start, at)]).toString();
                    assert.equal(normalize(text), insert.toString());
                } else {
                    text = insert.sliceString(0, insert.length, ending);
                }
                changes.push({start, end, newFrom, newTo, text});
            }, true);
            let output = raw;
            for (const {start, end, text} of changes.slice().reverse()) {
                output = Buffer.concat([output.subarray(0, start), Buffer.from(text), output.subarray(end)]);
            }
            const text = output.toString();
            assert.equal(normalize(text), tr.newDoc.toString());
            const afterByte = projectedOffsets(text).byteAt;
            Object.assign(row, {text, after: rangesAt(tr.newSelection, afterByte), afterMain: tr.newSelection.mainIndex,
                changes: changes.map(({start, end, newFrom, newTo, text}) => [start, end, afterByte(newFrom), afterByte(newTo), text]),
                event: tr.annotation(Transaction.userEvent), scroll: tr.scrollIntoView});
            if (replay) {
                assert(!mixed, 'history snapshots require a uniform line separator');
                let state = tr.state;
                row.history = [undo, redo].map(command => {
                    let transaction;
                    assert(command({state, dispatch(value) { transaction = value; }}), name);
                    assert(!transaction.changes.empty, name);
                    state = transaction.state;
                    const text = state.sliceDoc();
                    return {text, ranges: rangesAt(state.selection, projectedOffsets(text).byteAt),
                        main: state.selection.mainIndex, depth: [undoDepth(state), redoDepth(state)]};
                });
            }
        }
        console.log(JSON.stringify(row));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
