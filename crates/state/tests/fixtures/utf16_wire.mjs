// node crates/state/tests/fixtures/utf16_wire.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-utf16-wire.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {ChangeSet, EditorSelection, EditorState, Text} = await load('@codemirror/state');
    const H = '\ud83d', L = '\ude00';
    const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
    const stringify = value => JSON.stringify(value);
    const textWire = text => stringify(text.toJSON());
    const stateWire = state => stringify(state.toJSON());
    const selection = state => [state.selection.main.anchor, state.selection.main.head];
    const record = state => ({lines: textWire(state.doc), wire: stateWire(state), selection: selection(state)});
    for (const {name, lines, positions, separator, parts} of [
        {name: 'split pair and rejoin on inverse', lines: ['A😀B'], positions: [2, 1],
            parts: () => [2, [0, 'X'], 2]},
        {name: 'restore selection after mapped endpoints cross', lines: ['A😀BCDEF'], positions: [4, 2],
            parts: size => [1, [4, H + 'x' + L], size - 5]},
        {name: 'default separator and raw controls',
            lines: ['a' + H, L + '\r\nq', '\b\t\n\f\r \0\x1f"\\/\u2028\u2029�', ''], positions: [2, 1],
            parts: size => [1, 1, [1, H + '\r\n', L + '\n'], size - 3]},
        {name: 'configured separator with an isolated surrogate', separator: '|\ud800|',
            lines: ['a\r\n' + L + '😀', H, 'b\n\r'], positions: [5, 4],
            parts: size => [1, [2, H + '\0', '', L], size - 3]},
        {name: 'configured separator can pair with content', separator: L,
            lines: ['A' + H, L + 'B', '😀', ''], positions: [2, 1],
            parts: size => [[1, ''], [0], size - 1]},
        {name: 'configured separator uses non-overlapping matches', separator: '||',
            lines: ['a', '|b', ''], positions: [3, 2],
            parts: size => [size]},
        {name: 'empty configured separator falls back to defaults', separator: '',
            lines: ['', H + '\r\n', L, ''], positions: [1, 3],
            parts: size => [size]},
        {name: 'empty text and explicit zero unchanged', lines: [''], positions: [0, 0],
            parts: () => [0]},
    ]) {
        const config = separator === undefined ? {} : {extensions: EditorState.lineSeparator.of(separator)};
        const doc = Text.of(lines);
        const state = EditorState.create({doc, selection: EditorSelection.single(...positions), ...config});
        const changeInput = stringify(parts(doc.length));
        const changes = ChangeSet.fromJSON(JSON.parse(changeInput));
        const tx = state.update({changes});
        const inverse = tx.changes.invert(doc);
        const reversed = tx.state.update({changes: inverse, selection: state.selection}).state;
        assert(reversed.doc.eq(doc));
        assert.deepEqual(selection(reversed), positions);
        const restore = wire => record(EditorState.fromJSON(JSON.parse(wire), config));
        const desc = tx.changes.desc;
        const mappedPositions = Array.from({length: doc.length + 1}, (_, at) =>
            [desc.mapPos(at, -1), desc.mapPos(at, 1)]);
        console.log(stringify({name, separator: separator === undefined ? null : units(separator),
            before: record(state), changesInput: changeInput, changes: stringify(tx.changes.toJSON()),
            desc: stringify(desc.toJSON()), mappedPositions,
            inverse: stringify(inverse.toJSON()), after: record(tx.state),
            restoredBefore: restore(stateWire(state)), restoredAfter: restore(stateWire(tx.state))}));
    }
    const source = {
        doc: 'A😀\r\n' + H + '\r' + L + '\n',
        selection: {ranges: [{anchor: 6, head: 0}, {anchor: 2, head: 1}], main: 1},
        ['\ud800']: ['\udc00', {'\ud800': true}],
    };
    const restoreInput = stringify(source);
    console.log(stringify({name: 'keep the original main range from overlapping ranges', restoreInput,
        restored: record(EditorState.fromJSON(JSON.parse(restoreInput)))}));
} finally {
    rmSync(root, {recursive: true, force: true});
}
