// node view_observed_input.mjs <archive-root> > view_observed_input.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, readFileSync, rmSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectInput, projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'observed-input-'));
try {
    const {install, load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorSelection, EditorState, RangeSet, RangeValue, Transaction} = await load('@codemirror/state');
    const {url} = install('@codemirror/view');
    const src = readFileSync(url, 'utf8');
    const seam = 'function applyDefaultInsert(view, change, newSel) {';
    assert.equal(src.split(seam).length, 2);
    const patched = new URL('./observed-input-fixture.mjs', url);
    // Expose the original default planner; supply the host data it uses.
    writeFileSync(patched, src.replace(seam, 'export ' + seam));
    const {applyDefaultInsert, EditorView} = await import(patched.href);
    for (const [name, raw, ranges, main, offer, next, atoms = []] of [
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
    ]) {
        const {byteAt} = projectedOffsets(raw);
        const selections = EditorSelection.create(ranges.map(([a, b]) => EditorSelection.range(a, b)), main);
        const geometry = RangeSet.of(atoms.map(([from, to]) => new RangeValue().range(from, to)), true);
        const state = EditorState.create({doc: raw, selection: selections, extensions: [
            EditorState.allowMultipleSelections.of(true), EditorView.atomicRanges.of(() => geometry),
        ]});
        const [from, to, text] = offer;
        const change = {from, to, insert: state.toText(text)};
        const one = state.update({changes: change});
        const primary = next && EditorSelection.single(...next);
        const primaryAt = projectedOffsets(projectInput(raw, one)).byteAt;
        const tr = applyDefaultInsert({state, composing: false, inputState: {composing: -1}}, change, primary);
        const after = projectInput(raw, tr);
        const afterAt = projectedOffsets(after).byteAt;
        const edits = [];
        tr.changes.iterChanges((from, to, _a, _b, insert) => edits.push([byteAt(from), byteAt(to), insert.toString()]), true);
        console.log(JSON.stringify({name, raw, ranges: ranges.map(r => r.map(byteAt)), main,
            offer: [byteAt(from), byteAt(to), text], atoms: atoms.map(r => r.map(byteAt)),
            primary: next && next.map(primaryAt), after, edits,
            selection: tr.newSelection.ranges.map(r => [afterAt(r.anchor), afterAt(r.head), r.assoc]),
            afterMain: tr.newSelection.mainIndex, event: tr.annotation(Transaction.userEvent), scroll: tr.scrollIntoView}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
