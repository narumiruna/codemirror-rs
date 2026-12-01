// node merge_collapsed_remap.mjs <archive-dir> > merge_collapsed_remap.jsonl
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(realpathSync(tmpdir()), 'codemirror-merge-collapse.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {ChangeSet, EditorState} = await load('@codemirror/state');
    const {EditorView} = await load('@codemirror/view');
    const {getChunks, getOriginalDoc, originalDocChangeEffect, uncollapseUnchanged, unifiedMergeView} =
        await load('@codemirror/merge');
    const cases = [
        {name: 'two mapped ranges meet inside a line', a: 'one\ntwo\nold\na\nb\nlast', b: 'one\ntwo\nnew\na\nb\nlast',
            steps: [{side: 'both', from: 0, to: 12, insert: 'word'}, {expand: 4}, {expand: 0}]},
        {name: 'CRLF and supplementary text map both ranges to one start',
            a: 'pré😀\r\nkeep\r\nold\r\n🍎keep\r\nlast', b: 'pré😀\r\nkeep\r\nnew\r\n🍎keep\r\nlast',
            separator: '\r\n', steps: [{side: 'both', from: 0, to: 25, insert: '柚😀'}, {expand: 0}]},
        {name: 'nonempty ranges can shrink to two points at EOF', a: 'top\nold\nlast', b: 'top\nnew\nlast',
            steps: [{side: 'both', from: 0, to: 12, insert: ''}, {expand: 0}]},
        {name: 'an empty range does not survive deletion of preceding context', a: 'old\r\n\r\n', b: 'new\r\n\r\n',
            separator: '\r\n', margin: 1, steps: [{side: 'both', from: 0, to: 7, insert: ''}]},
        {name: 'a touched range also removes another range mapped to the same start',
            a: '\n\nold\n\n\n', b: '\n\nnew\n\n\n', steps: [{side: 'b', from: 0, to: 6, insert: ''}]},
        {name: 'a partial range survives an editor edit until a chunk touches it',
            a: 'before\nold\na\nb\nlast', b: 'before\nnew\na\nb\nlast', margin: 1,
            steps: [{side: 'b', from: 1, to: 14, insert: ''}, {expand: 0},
                {side: 'b', from: 2, to: 6, insert: 'new tail'}]},
    ];

    // Removing the second leading break pushes a change onto the first line
    // in the raw diff. The merged chunk still starts after the common break.
    for (const [label, separator, old, replacement] of [
        ['LF', '\n', 'old', 'new'],
        ['CRLF with supplementary characters', '\r\n', 'old🍋', 'new🍎'],
    ]) {
        const prefix = separator.repeat(2), suffix = separator.repeat(3);
        for (const [side, insert] of [['a', replacement], ['b', old]]) {
            cases.push({name: `editing ${side} at a leading blank line (${label})`,
                a: prefix + old + suffix, b: prefix + replacement + suffix, separator, margin: 1,
                steps: [{side, from: separator.length, to: prefix.length, insert}]});
        }
    }

    for (const test of cases) {
        const separator = test.separator ?? '\n';
        const original = EditorState.create({doc: test.a, extensions: EditorState.lineSeparator.of(separator)}).doc;
        let state = EditorState.create({doc: test.b, extensions: [
            EditorState.lineSeparator.of(separator), unifiedMergeView({
                original, collapseUnchanged: {margin: test.margin ?? 0, minSize: 1},
            }),
        ]});
        function byteOffsets(doc) {
            const offsets = [0];
            let pos = 0, bytes = 0;
            for (const scalar of doc.toString()) {
                pos += scalar.length;
                bytes += Buffer.byteLength(scalar === '\n' ? separator : scalar);
                offsets[pos] = bytes;
            }
            return offsets;
        }
        function position(doc, offset) {
            const pos = byteOffsets(doc).indexOf(offset);
            if (pos < 0) throw Error(`${test.name}: not an original byte boundary: ${offset}`);
            return pos;
        }
        function snapshot() {
            const a = getOriginalDoc(state), b = state.doc;
            const aBytes = byteOffsets(a), bBytes = byteOffsets(b);
            const collapsed = [];
            for (const set of state.facet(EditorView.decorations)) {
                if (typeof set !== 'function') set.between(0, b.length, (from, to, value) => {
                    if (value.spec.widget?.type === 'collapsed-unchanged-code') collapsed.push([bBytes[from], bBytes[to]]);
                });
            }
            return {a: a.sliceString(0, a.length, separator), b: state.sliceDoc(), collapsed,
                chunks: getChunks(state).chunks.map(c => [aBytes[c.fromA], aBytes[Math.min(a.length, c.toA)],
                    bBytes[c.fromB], bBytes[Math.min(b.length, c.toB)]])};
        }
        const initial = snapshot();
        const oracle = test.steps.map(step => {
            const edit = doc => ({from: position(doc, step.from), to: position(doc, step.to), insert: step.insert});
            const effects = step.expand !== undefined ? [uncollapseUnchanged.of(position(state.doc, step.expand))]
                : step.side === 'a' || step.side === 'both' ? [originalDocChangeEffect(state,
                    ChangeSet.of(edit(getOriginalDoc(state)), getOriginalDoc(state).length, separator))] : [];
            state = state.update({effects, changes: step.side === 'b' || step.side === 'both' ? edit(state.doc) : []}).state;
            return snapshot();
        });
        console.log(JSON.stringify({...test, initial, oracle}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
