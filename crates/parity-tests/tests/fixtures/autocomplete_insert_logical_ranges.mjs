// Replay from the repository root:
// node crates/parity-tests/tests/fixtures/autocomplete_insert_logical_ranges.mjs ARCHIVES | diff -u crates/parity-tests/tests/fixtures/autocomplete_insert_logical_ranges.jsonl -
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

// Map CodeMirror positions back to the original buffer, keeping its physical breaks.
function project(source, separator) {
    const lines = source.split(separator || /\r\n?|\n/);
    const offsets = new Map();
    let raw = 0, logical = 0;
    for (const line of lines) {
        offsets.set(logical, raw);
        for (const scalar of line) {
            logical += scalar.length;
            raw += scalar.length;
            offsets.set(logical, raw);
        }
        raw += separator?.length || (source.startsWith('\r\n', raw) ? 2 : 1);
        logical++;
    }
    return {
        text: lines.join('\n'),
        raw(pos) {
            assert.ok(offsets.has(pos), `Position ${pos} must be at a scalar boundary`);
            return offsets.get(pos);
        },
        byte(pos) { return Buffer.byteLength(source.slice(0, this.raw(pos))); },
    };
}

assert.equal(process.argv.length, 3, 'usage: node autocomplete_insert_logical_ranges.mjs ARCHIVES');
const scratch = mkdtempSync(join(tmpdir(), 'autocomplete-insert-logical-ranges-'));
try {
    const modules = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorSelection, EditorState, Transaction} = await modules.load('@codemirror/state');
    const {insertCompletionText} = await modules.load('@codemirror/autocomplete');
    for (const [name, separator, prefix, breaks, suffix] of [
        ['CRLF source matches LF and CR targets', null, 'head\r', ['\n', '\r\n', '\r', '\n'], '\r\ntail'],
        ['LF source matches CRLF and CR targets with the empty separator', '', 'head\r\n', ['\r\n', '\n', '\r', '\n'], '\rtail'],
        ['CR source matches LF and CRLF targets', null, 'head\n', ['\n', '\r', '\r\n', '\n'], '\r\ntail'],
        ['Explicit LF keeps a lone CR as text', '\n', 'head\n', ['\r', '\n', '\n', '\n'], '\ntail'],
    ]) {
        const chunks = breaks.map((lineBreak, i) => `🦀 clé${lineBreak}${i === 3 ? 'bad' : 'end'}`);
        const source = prefix + chunks.join(' / ') + suffix;
        const positions = project(source, separator);
        const logicalChunks = chunks.map(chunk => project(chunk, separator).text);
        const first = project(prefix, separator).text.length;
        const starts = logicalChunks.map((_, i) => first +
            logicalChunks.slice(0, i).reduce((offset, chunk) => offset + chunk.length + 3, 0));
        const heads = starts.map((start, i) => start + logicalChunks[i].length);
        const main = 1, from = starts[main] + '🦀 '.length, to = heads[main];
        const selection = EditorSelection.create(heads.map(pos => EditorSelection.cursor(pos)), main);
        const extensions = [EditorState.allowMultipleSelections.of(true)];
        if (separator !== null) extensions.push(EditorState.lineSeparator.of(separator));
        const state = EditorState.create({doc: source, selection, extensions});
        assert.equal(positions.text, state.doc.toString());
        const insert = 'résumé', changes = [], rawChanges = [];
        const tx = state.update(insertCompletionText(state, insert, from, to));
        tx.changes.iterChanges((start, end, _newStart, _newEnd, content) => {
            const value = content.toString();
            changes.push([positions.byte(start), positions.byte(end), value]);
            rawChanges.push([positions.raw(start), positions.raw(end), value]);
        });
        let output = source;
        for (const [start, end, value] of rawChanges.reverse()) {
            output = output.slice(0, start) + value + output.slice(end);
        }
        const after = project(output, separator);
        assert.equal(after.text, tx.newDoc.toString());
        console.log(JSON.stringify({name, separator, source, heads: heads.map(pos => positions.byte(pos)),
            main, range: [positions.byte(from), positions.byte(to)], insert, changes, output,
            after: tx.newSelection.ranges.map(range => after.byte(range.head)),
            afterMain: tx.newSelection.mainIndex, event: tx.annotation(Transaction.userEvent), scroll: tx.scrollIntoView}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
