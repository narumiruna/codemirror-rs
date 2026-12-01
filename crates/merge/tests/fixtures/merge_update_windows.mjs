// From the repository root:
// node crates/merge/tests/fixtures/merge_update_windows.mjs <archive-dir> > crates/merge/tests/fixtures/merge_update_windows.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

function span(doc, needle) {
    const start = doc.indexOf(needle);
    assert(start >= 0 && start === doc.lastIndexOf(needle), `expected a unique slice: ${needle}`);
    return [start, start + needle.length];
}

// Upstream Text represents each CRLF as one logical separator. Map its
// UTF-16 positions back to the native input, which retains the original bytes.
function byteOffsets(raw) {
    const offsets = new Map([[0, 0]]);
    let units = 0, bytes = 0;
    for (const scalar of raw.match(/\r\n|[\s\S]/gu) ?? []) {
        units += scalar === '\r\n' ? 1 : scalar.length;
        offsets.set(units, bytes += Buffer.byteLength(scalar));
    }
    return offsets;
}

function lookup(offsets, pos) {
    assert(offsets.has(pos), `not a scalar boundary: ${pos}`);
    return offsets.get(pos);
}

const cases = [
    {
        name: 'crlf-mid-line-windows', pad: 'row α😀··\r\n', repeat: 230,
        template: ['left A\r\n{pad}focals cat!\r\n{pad}right A', 'left BB\r\n{pad}focals cat!\r\n{pad}right B'],
        edits: [['B', [['cat', 'tiger']]], ['A', [['cat', 'tiger']]]],
        calls: [1, 1],
    },
    {
        name: 'disjoint-windows-retain-shifted-chunks', pad: 'α😀 data----\n', repeat: 180,
        template: [
            'left A\n{pad}cat first\n{pad}middle A\n{pad}dog second\n{pad}right A',
            'left BB\n{pad}cat first\n{pad}middle BB\n{pad}dog second\n{pad}right BB',
        ],
        edits: [['A', [['cat', 'kitten'], ['dog', 'p']]], ['B', [['cat', 'kitten'], ['dog', 'p']]]],
        calls: [2, 2],
    },
    {
        name: 'overlap-in-units-not-bytes', pad: 'η🍋 1234\n', repeat: 195,
        template: ['first A\n{pad}cat\n{pad}dog\n{pad}last A', 'first B\n{pad}cat\n{pad}dog\n{pad}last B'],
        edits: [['B', [['cat', 'kitten'], ['dog', 'p']]]],
        calls: [1],
    },
    {
        name: 'snap-to-existing-chunk', pad: '---α---12\n', repeat: 99,
        template: ['head\nleft A OLD\n{pad}cat\n{pad}last A\nfoot', 'head\nleft B LONG\n{pad}cat\n{pad}last B\nfoot'],
        edits: [['B', [['cat', 'kitten']]]],
        calls: [1],
    },
    {
        name: 'long-line-display-uses-document-boundaries', pad: 'é😎', repeat: 800,
        template: ['head\n{pad}-mark!{pad}\nfoot', 'head\n{pad}-mark!{pad}\nfoot'],
        edits: [['B', [['mark!', 'new mark!']]]],
        calls: [1],
    },
    {
        name: 'retain-adjacent-before-window', pad: 'x', repeat: 1000,
        template: ['left A\n{pad}cat !\nfoot', 'left B\n{pad}cat !\nfoot'],
        edits: [['B', [['cat', 'tiger']]]],
        calls: [1],
    },
    {
        name: 'retain-nearby-after-window-crlf', pad: 'é😀', repeat: 334,
        template: ['head\r\ncat-{pad}\r\n\r\nright A', 'head\r\ncat-{pad}\r\n\r\nright 🍋'],
        edits: [['A', [['cat', 'tiger']]]],
        calls: [1],
    },
    {
        name: 'adjacent-edits-skip-interior-surrogate-cut-on-left', pad: 'p', repeat: 998,
        template: [
            'left A\r\n😀{pad}xy-{pad}tail\r\nsafe gap\r\nlast A',
            'left B\r\n😀{pad}xy-{pad}tail\r\nsafe gap\r\nlast B',
        ],
        edits: [['B', [['x', 'long'], ['y', 'n']]], ['A', [['x', 'long'], ['y', 'n']]]],
        calls: [1, 1],
    },
    {
        name: 'adjacent-edits-skip-interior-surrogate-cut-on-right', pad: 'p', repeat: 998,
        template: [
            'left A\r\nhead{pad}-xy{pad}🚲tail\r\nsafe gap\r\nlast A',
            'left B\r\nhead{pad}-xy{pad}🚲tail\r\nsafe gap\r\nlast B',
        ],
        edits: [['A', [['x', ''], ['y', 'NEW']]], ['B', [['x', ''], ['y', 'NEW']]]],
        calls: [1, 1],
    },
    {
        name: 'surrogate-cut-falls-back', pad: '😀', repeat: 510,
        template: ['head\n{pad}-cat-{pad}\nfoot', 'head\n{pad}-cat-{pad}\nfoot'],
        edits: [['A', [['cat', 'tiger']]]],
        calls: [1],
        fallback: true,
    },
];

const scratch = mkdtempSync(join(realpathSync(tmpdir()), 'codemirror-merge-windows.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {Change, Chunk, diff} = await load('@codemirror/merge');
    const {EditorState} = await load('@codemirror/state');
    for (const {name, pad, repeat, template, edits, calls: counts, fallback} of cases) {
        const raw = template.map(doc => doc.replaceAll('{pad}', pad.repeat(repeat)));
        const docs = raw.map(doc => EditorState.create({doc}).doc);
        const steps = [];
        let latest;
        for (const [side, replacements] of [['build', []], ...edits]) {
            const index = side === 'A' ? 0 : 1;
            const state = EditorState.create({doc: docs[index]});
            if (name.startsWith('adjacent-edits') && steps.length === 1) {
                const [start, end] = span(state.doc.toString(), 'xy');
                const offset = name.endsWith('left') ? -1000 : 1000;
                const bytes = byteOffsets(raw[index]);
                assert(!bytes.has(start + 1 + offset), name);
                assert(bytes.has(start - 1000) && bytes.has(end + 1000), name);
            }
            const changes = state.changes(replacements.map(([needle, insert]) => {
                const [from, to] = span(state.doc.toString(), needle);
                raw[index] = raw[index].replace(needle, () => insert);
                return {from, to, insert};
            }));
            if (side !== 'build') {
                if (name.startsWith('adjacent-edits')) {
                    let individual = 0, joined = 0;
                    changes.iterChangedRanges(() => individual++, true);
                    changes.iterChangedRanges(() => joined++);
                    assert.deepEqual([individual, joined], [2, 1], name);
                }
                docs[index] = changes.apply(docs[index]);
            }
            const strings = docs.map(doc => doc.toString());
            const [a, b] = raw.map(byteOffsets);
            const callList = [];
            const coords = ([fromA, toA, fromB, toB]) => [lookup(a, fromA), lookup(a, toA), lookup(b, fromB), lookup(b, toB)];
            const config = {override(windowA, windowB) {
                const units = [...span(strings[0], windowA), ...span(strings[1], windowB)];
                const representable = units.every((pos, i) => (i < 2 ? a : b).has(pos));
                if (!representable) {
                    assert(fallback && side !== 'build', name);
                    callList.push({units});
                }
                // Cover the entire partial line in this case, to test chunk
                // expansion past the callback window on both sides.
                const changes = name.startsWith('long-line') && side !== 'build'
                    ? [new Change(0, windowA.length, 0, windowB.length)]
                    : diff(windowA, windowB, {scanLimit: 500});
                if (representable) {
                    const window = coords(units);
                    const raw = changes.map(c => coords([
                        units[0] + c.fromA, units[0] + c.toA, units[2] + c.fromB, units[2] + c.toB,
                    ]).map((pos, i) => pos - window[i < 2 ? 0 : 2]));
                    callList.push({window, raw});
                }
                return changes;
            }};
            latest = side === 'build' ? Chunk.build(...docs, config)
                : Chunk[`update${side}`](latest, ...docs, changes.desc, config);
            const step = {side, edits: replacements, calls: callList};
            if (!fallback || side === 'build') step.chunks = latest.map(c => {
                const range = coords([c.fromA, Math.min(c.toA, docs[0].length), c.fromB, Math.min(c.toB, docs[1].length)]);
                const changes = c.changes.map(ch => coords([
                    c.fromA + ch.fromA, c.fromA + ch.toA, c.fromB + ch.fromB, c.fromB + ch.toB,
                ]).map((pos, i) => pos - range[i < 2 ? 0 : 2]));
                return {range, changes, precise: c.precise};
            });
            steps.push(step);
        }
        assert.deepEqual(steps.map(step => step.calls.length), [1, ...counts], name);
        if (fallback) assert(steps[1].calls[0].units, name);
        if (name.startsWith('retain-')) {
            assert.equal(latest.length, 2, name);
            assert.equal(Chunk.build(...docs, {scanLimit: 500}).length, 1, name);
        }
        console.log(JSON.stringify({name, pad, repeat, template, steps}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
