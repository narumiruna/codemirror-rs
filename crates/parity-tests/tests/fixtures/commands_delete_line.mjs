// Regenerate with Node and the local directory of SHA-512-pinned npm archives.
import assert from 'node:assert/strict';
import {mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

// Positions are [one-based line, UTF-16 column]. Caret bounds use client
// coordinates. Block bounds are relative to the document top (100).
const cases = [
    {name: 'skip the remaining wrapped rows', source: 'a😀bcdefgh\r\nshort\r\nlast', wrap: 18,
        ranges: [[[1, 3], [1, 3], -1]],
        carets: [[[1, 3], [50, 104, 116]], [[2, 1], [43, 146, 162]]],
        blocks: [[[1, 3], [1, 0], 0, 45]], hits: [[[2, 1], -1]]},
    {name: 'unwrapped move honors the goal and skips an atom', source: 'keep\nkill\nsurvivor\nbottom',
        ranges: [[[2, 1], [2, 3], 0, 70, 3]],
        carets: [[[2, 3], [52, 110, 123]], [[3, 4], [60, 126, 138]]],
        atoms: [[[3, 3], [3, 6]]], hits: [[[3, 4], 1]]},
    {name: 'unmeasured wrapped head uses the ordinary scan', source: '前\r😀x\r\n後列\rrest', wrap: 18,
        ranges: [[[2, 3], [2, 2]]], carets: [[[3, 1], [45, 129, 141]]],
        blocks: [[[2, 2], [2, 0], 5, 25]], hits: [[[3, 1], 1]]},
    {name: 'line-start selection end does not delete that line', source: 'keep\naaaaaa\nbb\nrest', wrap: 18,
        ranges: [[[3, 0], [2, 1]]],
        carets: [[[2, 1], [44, 113, 125]], [[3, 1], [44, 151, 163]]],
        blocks: [[[2, 1], [2, 0], 10, 50]], hits: [[[3, 1], -1]]},
    {name: 'adjacent deletions collapse moved carets', source: 'keep\none\ntwo\nrest\nlast', main: 1,
        ranges: [[[2, 1], [2, 1]], [[3, 2], [3, 2]]],
        carets: [[[2, 1], [43, 110, 120]], [[3, 2], [46, 122, 132]], [[3, 3], [50, 136, 148]]],
        hits: [[[3, 2], 1], [[3, 3], -1]]},
    {name: 'view edge clears the goal before mapping', source: 'keep\nlast',
        ranges: [[[2, 4], [2, 4], -1, 35, 2]]},
    {name: 'state filter vetoes the proposed edit', source: 'kill\nsurvive', veto: true,
        ranges: [[[1, 1], [1, 1]]],
        carets: [[[1, 1], [43, 110, 120]], [[2, 2], [46, 122, 134]]], hits: [[[2, 2], -1]]},
    {name: 'empty document is handled', source: '', ranges: [[[1, 0], [1, 0]]]},
    {name: 'read-only state does not consult geometry', source: 'a\nb', readOnly: true, wrap: 18,
        ranges: [[[1, 0], [1, 0]]]},
];

assert.equal(process.argv.length, 3, 'usage: node commands_delete_line.mjs <archive directory>');
const scratch = mkdtempSync(join(realpathSync(tmpdir()), 'cm-delete-line.'));
try {
    const {install, load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState, EditorSelection, RangeSet, Transaction} = await load('@codemirror/state');
    const {deleteLine} = await load('@codemirror/commands');
    const {url} = install('@codemirror/view');
    // Keep the pinned command and the pinned vertical scan. Replace only
    // the DOM hit-test seam with deterministic host input.
    const seam = 'function posAtCoords(view, coords, precise, scanY) {';
    const js = readFileSync(url, 'utf8');
    assert.equal(js.split(seam).length, 2);
    const patched = new URL('./delete-line-fixture.mjs', url);
    writeFileSync(patched, js.replace(seam, `${seam}
    if (view.fixtureHit) return view.fixtureHit(coords, precise, scanY);`));
    const {EditorView, Decoration} = await import(patched.href);

    for (const {name, source, ranges, main = 0, wrap = null, carets = [], blocks = [], hits = [],
        atoms = [], veto = false, readOnly = false} of cases) {
        const {byteAt, units} = projectedOffsets(source);
        const doc = EditorState.create({doc: source}).doc;
        assert.equal(doc.length, units);
        const at = ([line, col]) => doc.line(line).from + col;
        const selection = EditorSelection.create(ranges.map(
            ([a, h, assoc = 0, goal, level]) => EditorSelection.range(at(a), at(h), goal, level, assoc)), main);
        const atomic = RangeSet.of(atoms.map(([a, b]) => Decoration.mark({}).range(at(a), at(b))), true);
        const state = EditorState.create({doc, selection, extensions: [
            EditorState.allowMultipleSelections.of(true), EditorState.readOnly.of(readOnly),
            EditorView.atomicRanges.of(() => atomic),
            ...(veto ? [EditorState.transactionFilter.of(() => [])] : []),
        ]});
        const describe = (selection, toByte) => ({main: selection.mainIndex, ranges: selection.ranges.map(r =>
            [toByte(r.anchor), toByte(r.head), r.assoc, r.goalColumn ?? null, r.bidiLevel ?? null])});
        const trace = [];
        let hitIndex = 0, draft, accepted;
        const rect = ([left, top, right, bottom]) => ({left, top, right, bottom});
        const blockAt = pos => {
            const [, from, top, bottom] = blocks.find(([p]) => at(p) === pos);
            trace.push(['block', byteAt(pos), [byteAt(at(from)), top + 100, bottom + 100]]);
            return {from: at(from), top, bottom};
        };
        const view = Object.assign(Object.create(EditorView.prototype), {
            viewState: {state, heightOracle: {lineWrapping: wrap !== null, lineHeight: wrap,
                get textHeight() {trace.push(['height', 12]); return 12;}}, lineBlockAt: blockAt},
            lineBlockAt: blockAt,
            coordsAtPos(pos, side) {
                const [, coords] = carets.find(([p]) => at(p) === pos) ?? [];
                const r = coords ? [coords[0], coords[1], coords[0], coords[2]] : null;
                trace.push(['coords', byteAt(pos), side, r]);
                return r && rect(r);
            },
            contentDOM: {getBoundingClientRect() {
                const bounds = [40, 100, 220, 195];
                trace.push(['bounds', bounds]);
                return rect(bounds);
            }},
            fixtureHit({x, y}, precise, scan) {
                const [p, assoc] = hits[hitIndex++], pos = at(p);
                trace.push(['hit', x, y, precise, scan, [byteAt(pos), assoc]]);
                return {pos, assoc};
            },
            dispatch(spec) {
                assert.equal(draft, undefined);
                draft = state.update({...spec, filter: false});
                accepted = state.update(spec);
            },
        });
        Object.defineProperties(view, {
            documentTop: {value: 100},
            defaultCharacterWidth: {get() {trace.push(['width', 7]); return 7;}},
        });
        const handled = deleteLine(view);
        assert.equal(hitIndex, hits.length, name);
        assert.equal(handled, !!draft, name);
        const row = {name, source, wrap, readOnly, veto, before: describe(state.selection, byteAt),
            atoms: atoms.map(pair => pair.map(p => byteAt(at(p)))), trace, handled};
        if (draft) {
            const edits = [];
            draft.changes.iterChanges((from, to, _a, _b, insert) => {
                assert.equal(insert.length, 0);
                edits.push([byteAt(from), byteAt(to)]);
            }, true);
            let raw = Buffer.from(source);
            for (const [from, to] of edits.slice().reverse())
                raw = Buffer.concat([raw.subarray(0, from), raw.subarray(to)]);
            const text = raw.toString();
            assert.equal(text.replace(/\r\n?/g, '\n'), draft.newDoc.toString());
            const after = describe(draft.newSelection, projectedOffsets(text).byteAt);
            const acceptedText = veto ? source : text;
            assert.equal(acceptedText.replace(/\r\n?/g, '\n'), accepted.newDoc.toString());
            Object.assign(row, {edits, after, text, event: draft.annotation(Transaction.userEvent), scroll: draft.scrollIntoView,
                accepted: describe(accepted.newSelection, projectedOffsets(acceptedText).byteAt), acceptedText});
        }
        console.log(JSON.stringify(row));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
