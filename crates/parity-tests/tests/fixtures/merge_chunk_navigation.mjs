// node merge_chunk_navigation.mjs <archive-dir> > merge_chunk_navigation.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

function byteOffsets(raw) {
    const offsets = new Map([[0, 0]]);
    let units = 0, bytes = 0;
    for (const scalar of raw.match(/\r\n|[\s\S]/gu) ?? []) {
        units += scalar === '\r\n' ? 1 : scalar.length;
        offsets.set(units, bytes += Buffer.byteLength(scalar));
    }
    return offsets;
}

const scratch = mkdtempSync(join(realpathSync(tmpdir()), 'codemirror-merge-navigation.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState, Transaction} = await load('@codemirror/state');
    const {goToNextChunk, goToPreviousChunk, unifiedMergeView} = await load('@codemirror/merge');
    const scenarios = [
        ['multiple', 'same\nold 🍎\nseparate long bridge\nold tail',
            'same\nnew 🍋\nseparate long bridge\nnew tail', [[0, 0], [5, 5], [1, 12], [13, 13], [14, 14], [41, 41]]],
        ['crlf', 'same\r\nold 🍎\r\nseparate long bridge\r\nold tail',
            'same\r\nnew 🍋\r\nseparate long bridge\r\nnew tail', [[0, 0], [41, 5], [14, 14]]],
        ['empty-destination', 'same\nmore\nseparate long bridge\nend',
            'same\nseparate long bridge\nend', [[0, 0], [5, 5], [6, 6]]],
        ['no-changes', 'same', 'same', [[0, 0]]],
    ];
    for (const [name, a, b, positions] of scenarios) {
        const offsets = byteOffsets(b);
        const original = EditorState.create({doc: a}).doc;
        const base = EditorState.create({doc: b, extensions: unifiedMergeView({original})});
        const bytes = position => {
            assert(offsets.has(position), `${name}: non-scalar endpoint ${position}`);
            return offsets.get(position);
        };
        for (const [anchor, head] of positions) {
            const state = base.update({selection: {anchor, head}}).state;
            for (const [direction, command] of [['next', goToNextChunk], ['previous', goToPreviousChunk]]) {
                let tx;
                const ran = command({state, dispatch: transaction => { tx = transaction; }});
                assert.equal(ran, tx !== undefined);
                let result = null;
                if (tx) {
                    assert(tx.changes.empty && !tx.scrollIntoView);
                    assert.equal(tx.effects.length, 1);
                    const {range, x, y, xMargin, yMargin} = tx.effects[0].value;
                    result = {
                        position: bytes(tx.newSelection.main.head),
                        event: tx.annotation(Transaction.userEvent),
                        // The upstream view clips its virtual EOF before revealing it.
                        target: [bytes(Math.min(base.doc.length, range.anchor)), bytes(range.head)],
                        x, y, xMargin, yMargin,
                    };
                }
                console.log(JSON.stringify({name, a, b, start: [bytes(anchor), bytes(head)], direction, result}));
            }
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
