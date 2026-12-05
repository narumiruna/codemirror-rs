// node crates/parity-tests/tests/fixtures/utf16_vertical_geometry.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const lines = ['a😀x\r', 'b\ud800c', '', 'd\ude00f', 'last'];
const scroller = {client: 80, scroll: 250, window: 700, row: 20,
    margins: [{top: 4, bottom: 9}, {top: 12, bottom: 7}], bounds: [100, 180, 128, 145]};
const edge = {...scroller, bounds: [100, 180, 112, 145]};
const parent = {...scroller, client: 80, scroll: 82, window: 400};
const tiny = {...scroller, client: 10, scroll: 13};
const step = (command, moves = [], boundaries = []) => ({command, moves, boundaries});
const cases = [
    {name: 'line up falls back to the wrapped boundary with the original association',
        ranges: [[2, 2, -1, 3, 4.5], [9, 12, -1, 2, 9]], main: 1,
        steps: [step('cursorLineUp', [[2, 1, null, 99]], [[1, -1]])]},
    {name: 'line down can dispatch an association-only fallback', ranges: [[2, 2, -1]],
        steps: [step('cursorLineDown', [[2, 1]], [[2, 1]]), step('undoSelection')]},
    {name: 'extension flips an undirectional range and drops level zero from the moving head',
        ranges: [[2, 4, 0, 0, null, true], [11, 10, 1, 3, 17]], main: 1, readOnly: true,
        steps: [step('selectLineUp', [[1, 1, 0, 6], [9, 1, 4, 17]]),
            step('selectLineDown', [[2, -1, 1, 6], [10, -1, 2, 17]]), step('undoSelection'), step('redoSelection')]},
    {name: 'line extension does not fall back and ignores an association-only change', ranges: [[2, 2, -1]],
        steps: [step('selectLineDown', [[2, 1, 2]])]},
    {name: 'page cursor uses effective scroller height and reveals the new main at the old margin',
        ranges: [[0, 2], [6, 6, 1, 2, 4.25]], main: 1, viewport: scroller,
        steps: [step('cursorPageDown', [[11, -1, 2, 4.25]]), step('undoSelection'), step('redoSelection')]},
    {name: 'page with caret touching effective top edge requests ordinary reveal',
        ranges: [[12, 12]], viewport: edge,
        steps: [step('cursorPageUp', [[2, 1, 1, 7]])]},
    {name: 'page with caret touching effective bottom edge requests ordinary reveal',
        ranges: [[12, 12]], viewport: {...scroller, bounds: [100, 180, 155, 171]},
        steps: [step('cursorPageUp', [[2, 1, 1, 7]])]},
    {name: 'page with missing caret bounds requests ordinary reveal',
        ranges: [[12, 12]], viewport: {...scroller, bounds: null},
        steps: [step('cursorPageUp', [[2, 1, 1, 7]])]},
    {name: 'page can collapse ranges without asking for movement or using the window geometry',
        ranges: [[4, 2]], viewport: parent, steps: [step('cursorPageUp')]},
    {name: 'parent scroll uses the window height at the exact self-scroll threshold',
        ranges: [[2, 2]], viewport: parent, steps: [step('cursorPageDown', [[11, -1, 3, 7]])]},
    {name: 'page under one row clamps to line height and selection never sets an alignment effect',
        ranges: [[2, 4, 0, 0, null, true], [6, 6]], main: 1, viewport: tiny,
        steps: [step('selectPageUp', [[0, 1, 1, 6], [2, 1, 3, 12]])]},
    {name: 'page ignores association and bidi alone but records a change of goal column',
        ranges: [[2, 2, -1, 1, 6]], viewport: scroller,
        steps: [step('cursorPageUp', [[2, 1, 3, 6]]), step('cursorPageDown', [[2, 1, 3, 7]]), step('undoSelection')]},
    {name: 'add below steps through multiple wraps and skips duplicate heads', ranges: [[2, 2], [6, 6, -1, 3, 6]],
        steps: [step('addCursorBelow', [[3, -1, 1, 9], [4, 1, 2, 9], [6, -1, 1, 9], [10, -1, 2, 6]]),
            step('undoSelection'), step('redoSelection')]},
    {name: 'add above skips the first line, merges into a range, and makes that range primary',
        ranges: [[0, 4], [11, 12, -1, 3, 18]], main: 1,
        steps: [step('addCursorAbove', [[11, 1, 3, 18], [2, 1, 2, 18]])]},
    {name: 'add above stops at a blocked row and does not dispatch', ranges: [[10, 10]],
        steps: [step('addCursorAbove', [[10, 1, 3, 6]])]},
    {name: 'add below leaves only the newly-primary range in single-selection mode',
        ranges: [[7, 7]], multiple: false, steps: [step('addCursorBelow', [[11, -1, 3, 8]])]},
];

assert.equal(process.argv.length, 3, 'provide the SHA-512-pinned npm archive directory');
const scratch = mkdtempSync(join(tmpdir(), 'cm-utf16-vertical.'));
const originalNow = Date.now;
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), scratch);
    assert.equal(pins.get('@codemirror/commands').version, '6.11.2');
    const {EditorState, EditorSelection, Text, Transaction} = await load('@codemirror/state');
    const {EditorView} = await load('@codemirror/view');
    const commands = await load('@codemirror/commands');
    const units = str => Array.from({length: str.length}, (_, i) => str.charCodeAt(i));
    const showRange = r => [r.anchor, r.head, r.assoc, r.bidiLevel, r.goalColumn ?? null, r.undirectional];
    const show = sel => ({main: sel.mainIndex, ranges: sel.ranges.map(showRange)});
    const doc = Text.of(lines);
    for (const {name, ranges, main = 0, multiple = true, readOnly = false, viewport, steps} of cases) {
        let time = 0;
        Date.now = () => time;
        let state = EditorState.create({doc, extensions: [commands.history(), EditorState.allowMultipleSelections.of(multiple),
            EditorState.readOnly.of(readOnly), EditorState.lineSeparator.of('::'),
            ...(viewport?.margins ?? []).map(margin => EditorView.scrollMargins.of(() => margin))],
            selection: EditorSelection.create(ranges.map(([a, h, assoc, bidi, goal, undirectional]) =>
                undirectional ? EditorSelection.undirectionalRange(a, h) : EditorSelection.range(a, h, goal ?? undefined, bidi ?? undefined, assoc)), main)});
        const before = show(state.selection);
        const replay = steps.map(({command, moves, boundaries}, i) => {
            time = (i + 1) * 100;
            let tx, move = 0, boundary = 0;
            const calls = [];
            const view = {state, dispatch(...specs) {
                assert.equal(tx, undefined, name);
                tx = specs.length === 1 ? specs[0] : state.update(...specs);
            }, moveVertically(start, forward, distance) {
                calls.push(['move', showRange(start), forward, distance ?? null]);
                const [head, assoc, bidi, goal] = moves[move++];
                return EditorSelection.cursor(head, assoc, bidi ?? undefined, goal ?? undefined);
            }, moveToLineBoundary(start, forward) {
                calls.push(['boundary', showRange(start), forward]);
                return EditorSelection.cursor(...boundaries[boundary++]);
            }, coordsAtPos(head) {
                calls.push(['coords', head]);
                return viewport.bounds ? {top: viewport.bounds[2], bottom: viewport.bounds[3]} : null;
            }};
            if (viewport) Object.assign(view, {
                scrollDOM: {clientHeight: viewport.client, scrollHeight: viewport.scroll,
                    getBoundingClientRect: () => ({top: viewport.bounds?.[0] ?? 100, bottom: viewport.bounds?.[1] ?? 180})},
                dom: {ownerDocument: {defaultView: {innerHeight: viewport.window}}}, defaultLineHeight: viewport.row,
            });
            const handled = commands[command](view);
            assert.equal(handled, !!tx, name);
            assert.equal(move, moves.length, name);
            assert.equal(boundary, boundaries.length, name);
            if (tx) {
                state = tx.state;
                assert.equal(state.doc, doc, name);
            }
            return {command, time, moves, boundaries, calls, handled, after: show(state.selection),
                event: tx?.annotation(Transaction.userEvent) ?? null, scroll: tx?.scrollIntoView ?? false,
                effects: tx?.effects.map(({value}) => [value.range.head, value.y, value.yMargin, value.x, value.xMargin]) ?? [],
                history: state.toJSON({history: commands.historyField}).history};
        });
        console.log(JSON.stringify({name, lines: lines.map(units), before, multiple, readOnly, viewport, replay}));
    }
} finally {
    Date.now = originalNow;
    rmSync(scratch, {recursive: true, force: true});
}
