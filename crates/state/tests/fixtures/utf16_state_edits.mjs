// node crates/state/tests/fixtures/utf16_state_edits.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-utf16-state.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {ChangeSet, EditorSelection, EditorState, Text} = await load('@codemirror/state');
    const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
    const lines = text => text.toJSON().map(units);
    const wire = changes => changes.toJSON().map(part =>
        Array.isArray(part) ? [part[0], ...part.slice(1).map(units)] : part);
    const spec = (from, to, ...insert) => ({from, to, insert: Text.of(insert.length ? insert : [''])});
    const encode = specs => specs.map(({from, to, insert}) => ({from, to, insert: lines(insert)}));
    const A = ['A😀B'], H = '\ud83d', L = '\ude00';
    for (const [name, docLines, caret, edits] of [
        ['insert between halves', A, 2, [spec(2, 2, 'X')]],
        ['remove the high half', A, 2, [spec(1, 2)]],
        ['remove the low half', A, 2, [spec(2, 3)]],
        ['markers survive a seam replacement', ['a' + H + '\r', L + 'b\n', '�'], 2,
            [spec(2, 4, H, L + '\n')]],
        ['same bytes with a new break', ['a\nb'], 2, [spec(0, 3, 'a', 'b')]],
        ['same-text replacement remains an edit', A, 2, [spec(0, 4, ...A)]],
        ['overlapping specifications bind to the old units', A, 2,
            [spec(2, 3, 'λ'), spec(0, 2, H), spec(1, 1, L)]],
    ]) {
        const doc = Text.of(docLines);
        const state = EditorState.create({doc, selection: EditorSelection.single(caret)});
        const change = ChangeSet.of(edits, doc.length);
        const tx = state.update({changes: change});
        const inverse = tx.changes.invert(doc);
        assert(inverse.apply(tx.newDoc).eq(doc));
        const positions = Array.from({length: doc.length + 1}, (_, at) =>
            [tx.changes.mapPos(at, -1), tx.changes.mapPos(at, 1)]);
        console.log(JSON.stringify({kind: 'state', name, lines: lines(doc), caret, edits: encode(edits),
            wire: wire(tx.changes), inverse: wire(inverse), result: lines(tx.newDoc),
            selection: tx.newSelection.main.head, positions}));
    }
    for (const [name, docLines, first, second] of [
        ['compose can cut newly inserted text at a unit seam', ['AB'],
            [spec(1, 1, '😀')], [spec(2, 2, 'x')]],
        ['compose preserves line arrays and lone surrogate content', ['a\r', L + 'x'],
            [spec(1, 1, '😀\n', H)], [spec(2, 3), spec(4, 6, L + '\r')]],
    ]) {
        const doc = Text.of(docLines);
        const a = ChangeSet.of(first, doc.length), b = ChangeSet.of(second, a.newLength);
        const composed = a.compose(b);
        assert(composed.apply(doc).eq(b.apply(a.apply(doc))));
        console.log(JSON.stringify({kind: 'compose', name, lines: lines(doc), first: encode(first),
            second: encode(second), wire: wire(composed), result: lines(composed.apply(doc))}));
    }
    for (const [name, docLines, first, second] of [
        ['concurrent inserts at the seam', A, [spec(2, 2, H)], [spec(2, 2, L + 'λ')]],
        ['remove one half while inserting at the seam', A, [spec(1, 2)], [spec(2, 2, 'x', L)]],
        ['rebase opposite edits in the two surrogate halves', [H, L + '😀'],
            [spec(2, 4, 'x')], [spec(3, 5, H + '\n')]],
    ]) {
        const doc = Text.of(docLines);
        const a = ChangeSet.of(first, doc.length), b = ChangeSet.of(second, doc.length);
        const afterA = b.map(a), afterB = a.map(b, true);
        const result = afterA.apply(a.apply(doc));
        assert(result.eq(afterB.apply(b.apply(doc))));
        console.log(JSON.stringify({kind: 'rebase', name, lines: lines(doc), first: encode(first),
            second: encode(second), afterA: wire(afterA), afterB: wire(afterB), result: lines(result)}));
    }
    const doc = Text.of(['a' + H, L + '😀' + 'x']);
    const initial = [[5, 4], [1, 1], [2, 3]], primary = 0;
    const selection = EditorSelection.create(initial.map(([anchor, head]) => EditorSelection.range(anchor, head)), primary);
    const change = ChangeSet.of([spec(3, 7, H, L)], doc.length);
    const selected = selection.map(change);
    const record = value => ({main: value.mainIndex,
        ranges: value.ranges.map(({anchor, head, from, to}) => [anchor, head, from, to])});
    console.log(JSON.stringify({kind: 'selection', name: 'selection normalization and a covering edit', lines: lines(doc),
        initial, primary, edits: encode([spec(3, 7, H, L)]), before: record(selection), after: record(selected)}));
} finally {
    rmSync(root, {recursive: true, force: true});
}
