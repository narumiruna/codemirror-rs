// node view_observed_input.mjs <archive-root> > view_observed_input.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, readFileSync, rmSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectInput, projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

function storedByteAt(text) {
    const offsets = [0];
    let byte = 0;
    // Unlike raw input, every CR and LF in a prebuilt Text has its own UTF-16 unit.
    for (const ch of text.toString()) {
        if (ch.length === 2) offsets.push(null);
        offsets.push(byte += Buffer.byteLength(ch));
    }
    return unit => {
        const at = offsets[unit];
        assert(Number.isSafeInteger(at), 'expected a stored UTF-8 boundary');
        return at;
    };
}

const scratch = mkdtempSync(join(tmpdir(), 'observed-input-'));
try {
    const {install, load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorSelection, EditorState, RangeSet, RangeValue, Text, Transaction} = await load('@codemirror/state');
    const {url} = install('@codemirror/view');
    const src = readFileSync(url, 'utf8');
    const seam = 'function applyDefaultInsert(view, change, newSel) {';
    assert.equal(src.split(seam).length, 2);
    const patched = new URL('./observed-input-fixture.mjs', url);
    // Expose the original default planner; supply the host data it uses.
    writeFileSync(patched, src.replace(seam, 'export ' + seam));
    const {applyDefaultInsert, EditorView} = await import(patched.href);
    for (const [name, source, ranges, main, offer, next, atoms = [], separator] of [
        ['expand a one-third edit and preserve surrounding primary text', 'ab猫def\r\nXYZ', [[0, 6], [7, 10]], 0, [2, 4, 'Q'], [3, 3]],
        ['count UTF-16 units, not UTF-8 bytes', 'a🦀bcde\r\nyz!', [[0, 7], [8, 10]], 0, [1, 3, 'ñ'], [2, 2]],
        ['a whole astral character counts as two units', 'a🦀bcd\r\nyz', [[0, 6], [7, 9]], 0, [1, 3, 'ñ'], [2, 2]],
        ['expand an empty change at the main caret across all cursors', 'x\r\ny', [[1, 1], [3, 3]], 1, [3, 3, '!'], null],
        ['keep other ranges at the old logical positions', 'ab😀x\r\n猫多', [[1, 1], [6, 6]], 0, [0, 0, '界'], [1, 0]],
        ['expanded deletion when host selection is absent', 'first\nnext', [[0, 5], [6, 10]], 1, [7, 9, ''], null],
        ['do not expand when the primary caret is elsewhere', 'abc\r\nxyz', [[0, 3], [4, 7]], 0, [1, 2, '🤔'], [0, 0]],
        ['walk left to the outer overlapping atomic edge', 'abcdefghij', [[4, 4], [8, 8]], 0, [1, 1, '水'], [2, 2], [[1, 3], [2, 5]]],
        ['walk right for a replacement beyond the primary selection', 'abcdefghij', [[0, 0], [1, 4]], 1, [7, 8, '水'], [9, 10], [[3, 5], [4, 7]]],
        ['a replacement to the left does not use the atomic edge', 'abcdefghij', [[3, 5], [7, 7]], 0, [1, 2, '水'], [2, 2], [[1, 4]]],
        ['a boundary is not atomic', 'abcdefghij', [[2, 2], [8, 8]], 0, [5, 5, '!'], [6, 6], [[2, 5]]],
        ['insert at a stored LF after content CR', ['🐙\r', 'tail'], [[3, 3], [6, 6]], 0, [3, 3, '猫'], [4, 4], [], '||'],
        ['replace a stored LF and retain secondary editor coordinates', ['a\r', 'bc🐙d'], [[0, 1], [7, 7]], 0, [2, 4, 'Ω'], [2, 2], [], '||'],
        ['delete up to a stored LF to leave it next to content CR', ['a\rQ', 'tail'], [[0, 0]], 0, [2, 3, ''], [2, 2], [], '||'],
        ['expand with an untouched stored LF and content CRLF', ['a\r\nb\r', 'c🐙dE', 'wxyz'], [[0, 11], [12, 16]], 0, [6, 10, 'Q'], [7, 7], [], '||'],
        ['count content CRLF in the whole selection', ['a\r\nb', 'XYZ'], [[0, 4], [5, 8]], 0, [3, 4, 'Q'], null, [], '||'],
        ['count content CRLF in the replaced range', ['a\r\nbcd', 'xy'], [[0, 6], [7, 9]], 0, [1, 3, 'Q'], [2, 2], [], '||'],
        ['retain secondary editor coordinates after replacing content CRLF', ['a\r\nb🐙c', 'tail'], [[0, 0], [7, 7]], 0, [1, 3, '界'], [2, 2]],
        ['accept the post-edit caret at a stored LF after CR', ['a\r', '🐙tail'], [[0, 0], [6, 6]], 0, [5, 5, '!'], [2, 2]],
        ['walk left to a stored LF atomic edge', ['a\r', 'bc🐙d'], [[4, 4]], 0, [2, 2, '猫'], [3, 3], [[2, 5]], '||'],
    ]) {
        const lines = Array.isArray(source) ? source : null;
        const doc = lines ? Text.of(lines) : source;
        const raw = doc.toString();
        const byteAt = lines ? storedByteAt(doc) : projectedOffsets(raw).byteAt;
        const selections = EditorSelection.create(ranges.map(([a, b]) => EditorSelection.range(a, b)), main);
        const geometry = RangeSet.of(atoms.map(([from, to]) => new RangeValue().range(from, to)), true);
        const state = EditorState.create({doc, selection: selections, extensions: [
            EditorState.allowMultipleSelections.of(true), EditorView.atomicRanges.of(() => geometry),
            separator ? EditorState.lineSeparator.of(separator) : [],
        ]});
        if (lines) assert.equal(state.doc, doc);
        const [from, to, text] = offer;
        const change = {from, to, insert: lines ? Text.of([text]) : state.toText(text)};
        const one = state.update({changes: change});
        const primary = next && EditorSelection.single(...next);
        const primaryAt = lines ? storedByteAt(one.newDoc) : projectedOffsets(projectInput(raw, one)).byteAt;
        const tr = applyDefaultInsert({state, composing: false, inputState: {composing: -1}}, change, primary);
        const after = lines ? tr.newDoc.toString() : projectInput(raw, tr);
        const afterAt = lines ? storedByteAt(tr.newDoc) : projectedOffsets(after).byteAt;
        const edits = [], insertLines = [];
        tr.changes.iterChanges((from, to, _a, _b, insert) => {
            edits.push([byteAt(from), byteAt(to), insert.toString()]);
            if (lines) insertLines.push(insert.toJSON());
        }, true);
        console.log(JSON.stringify({name, raw, ranges: ranges.map(r => r.map(byteAt)), main,
            offer: [byteAt(from), byteAt(to), text], atoms: atoms.map(r => r.map(byteAt)),
            primary: next && next.map(primaryAt), after, edits,
            selection: tr.newSelection.ranges.map(r => [afterAt(r.anchor), afterAt(r.head), r.assoc]),
            afterMain: tr.newSelection.mainIndex, event: tr.annotation(Transaction.userEvent), scroll: tr.scrollIntoView,
            ...(lines && {lines, separator, insertLines, afterLines: tr.newDoc.toJSON()})}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
