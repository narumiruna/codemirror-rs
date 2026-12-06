// node crates/parity-tests/tests/fixtures/utf16_measured_delete_line.mjs <local-archive-dir>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const linuxDelete = ['K', 75, 'cs'], macDelete = ['K', 75, 'ms'];
const linuxUndo = ['z', 90, 'c'], linuxRedo = ['Z', 90, 'cs'];
const macUndo = ['z', 90, 'm'], macRedo = ['Z', 90, 'ms'];
const cursor = (head, assoc = 0, bidi = null, goal = null) => [head, head, assoc, bidi, goal];
const cases = [
    {name: 'separate blocks, wrapped distances, surrogate-interior caret, chained atoms, and history',
        lines: ['\t😀\ud800tail', 'A\udfff', 'untouched', ' xx ', 'B', '끝😀'],
        selection: [cursor(2, -1, 1, 6.5), [25, 23, 1, null, null]], main: 1,
        lineHeight: 17, documentTop: 50, atoms: [[12, 15], [14, 17]],
        keys: [linuxDelete, linuxUndo, linuxRedo], moves: [
            {head: 2, blockBottom: 48, caretBottom: 64, atomWalk: true},
            {head: 23, blockBottom: 137.25, caretBottom: 171, raw: cursor(28, 1, 2, 14.25)},
        ]},
    {name: 'wrap on but caret unmeasured; preserve literal CR LF and lone surrogates',
        lines: ['a\ud800b', '\r😀\n\udfff'], separator: '\r\n', selection: [cursor(1)],
        lineHeight: 16, documentTop: -50, keys: [linuxDelete, linuxUndo, linuxRedo],
        moves: [{head: 1, blockBottom: 33, raw: cursor(6, 1, 1, 8.75)}]},
    {name: 'unwrapped bottom deletion keeps preceding line and its caret affinity', platform: 'mac',
        lines: ['q', '😀\udfff'], selection: [cursor(3, 1)], keys: [macDelete, macUndo, macRedo],
        moves: [{head: 3, raw: cursor(5, -1)}]},
    {name: 'accepted filtered deletion still publishes selection, event and scroll',
        lines: ['first', '\ud800 second'], selection: [cursor(1)], filter: true, basic: true,
        keys: [linuxDelete, linuxUndo], moves: [{head: 1, raw: cursor(8, -1, 1, 2.5)}]},
    {name: 'read-only declines before using wrap geometry', lines: ['😀', '\udfff'],
        selection: [cursor(1)], readOnly: true, lineHeight: 16, basic: true,
        keys: [linuxDelete, linuxUndo], moves: []},
    {name: 'empty document accepts and reveals a selection without an edit', lines: [''],
        selection: [cursor(0)], keys: [linuxDelete, linuxUndo], moves: [{head: 0, raw: cursor(0)}]},
    {name: 'standard catalog does not capture the default Delete Line key', catalog: 'standardKeymap',
        lines: ['\ud800', '😀'], selection: [cursor(0)], keys: [linuxDelete, ['ArrowDown', 40, '']],
        moves: [{head: 0, raw: cursor(2, 1, null, 2.5)}]},
    {name: 'Emacs Ctrl-k deletes to the block end, then only the stored break', catalog: 'emacsStyleKeymap',
        lines: ['😀x', '\udfff'], selection: [cursor(1)],
        keys: [linuxDelete, ['k', 75, 'c'], ['k', 75, 'c'], linuxUndo, linuxUndo], moves: []},
];

assert.equal(process.argv.length, 3, 'provide the local npm archive directory');
const archives = resolve(process.argv[2]);
const time = Date.now;
try {
    for (const platform of ['linux', 'mac']) {
        Object.defineProperty(globalThis, 'navigator', {configurable: true, value: {
            platform: platform === 'mac' ? 'MacIntel' : 'Linux x86_64', userAgent: '', vendor: '',
        }});
        const scratch = mkdtempSync(join(tmpdir(), 'cm-utf16-delete-line.'));
        try {
            await replay(platform, pinnedModules(archives, scratch, {offline: true}).load);
        } finally {
            rmSync(scratch, {recursive: true, force: true});
        }
    }
} finally {
    Date.now = time;
}

async function replay(platform, load) {
    const {EditorState, EditorSelection, RangeSet, RangeValue, Text, Transaction} = await load('@codemirror/state');
    const {BlockType, EditorView, keymap, runScopeHandlers} = await load('@codemirror/view');
    const commands = await load('@codemirror/commands');
    const range = r => [r.anchor, r.head, r.assoc, r.bidiLevel, r.goalColumn ?? null, r.undirectional];
    const create = ([a, h, assoc, bidi, goal]) => EditorSelection.range(a, h, goal ?? undefined, bidi ?? undefined, assoc);
    const fields = {history: commands.historyField};
    let accepted, tr;
    const wrapped = new Map();
    for (const [name, command] of Object.entries(commands)) {
        wrapped.set(command, view => {
            if (!command(view)) return false;
            accepted = name;
            return true;
        });
    }
    const keyBindings = bindings => keymap.of(bindings.map(b => ({...b, run: wrapped.get(b.run), shift: wrapped.get(b.shift)})));
    for (const {lines, selection, keys, moves, ...input} of cases.filter(s => (s.platform ?? 'linux') === platform)) {
        let ms = 1_000, nextMove = 0, calls;
        Date.now = () => ms;
        const state = EditorState.create({doc: Text.of(lines),
            selection: EditorSelection.create(selection.map(create), input.main ?? 0),
            extensions: [commands.history(), keyBindings(commands[input.catalog ?? 'defaultKeymap']),
                keyBindings(commands.historyKeymap), EditorState.allowMultipleSelections.of(true),
                EditorState.readOnly.of(!!input.readOnly),
                ...(input.separator == null ? [] : [EditorState.lineSeparator.of(input.separator)]),
                ...(input.filter ? [EditorState.changeFilter.of(() => false)] : [])]});
        // Use the pinned View's real atomic skip for the measured move into
        // line 3. Keep that line outside the stub viewport so its raw caret
        // can be estimated from the goal column, with no browser text metrics.
        const atomic = (input.atoms ?? []).map(([from, to]) =>
            EditorView.atomicRanges.of(() => RangeSet.of(new RangeValue().range(from, to))));
        function atomMove(start, forward, distance, extensions) {
            const line = state.doc.line(3), caretBottom = moves[0].caretBottom;
            const geometry = {
                state: EditorState.create({doc: state.doc, extensions}),
                viewState: {paddingTop: 0, docHeight: 200, heightOracle: {textHeight: input.lineHeight}},
                documentTop: input.documentTop,
                contentDOM: {getBoundingClientRect: () => ({top: input.documentTop, bottom: 250, left: 0})},
                viewport: {from: 0, to: state.doc.line(1).to},
                defaultCharacterWidth: 1 / start.goalColumn,
                elementAtHeight: () => ({type: BlockType.Text, from: line.from, to: line.to, height: 17}),
                coordsAtPos: head => head === start.head ? {top: caretBottom - 17, bottom: caretBottom} : {top: 100, bottom: 117},
            };
            return EditorView.prototype.moveVertically.call(geometry, start, forward, distance);
        }
        const view = Object.assign(Object.create(EditorView.prototype), {
            viewState: {state},
            dispatch(spec) {
                assert.equal(tr, undefined);
                tr = spec instanceof Transaction ? spec : view.state.update(spec);
                view.viewState.state = tr.state;
            },
            lineBlockAt(head) {
                const line = this.state.doc.lineAt(head);
                if (input.lineHeight == null) {
                    calls.push(['block', head, line.from, line.to]);
                    return line;
                }
                assert.equal(head, moves[nextMove].head);
                return {from: line.from, to: line.to, bottom: moves[nextMove].blockBottom};
            },
            coordsAtPos(head, assoc) {
                assert.equal(head, moves[nextMove].head);
                const {blockBottom, caretBottom} = moves[nextMove];
                const wrap = caretBottom == null ? null : [blockBottom + input.documentTop, caretBottom, input.lineHeight];
                calls.push(['wrap', head, assoc, wrap]);
                return caretBottom == null ? null : {bottom: caretBottom};
            },
            moveVertically(start, forward, distance) {
                const move = moves[nextMove++];
                assert.equal(start.head, move.head);
                const raw = move.atomWalk ? atomMove(start, forward, distance, []) : create(move.raw);
                calls.push(['move', range(start), forward, distance ?? null, range(raw)]);
                return move.atomWalk ? atomMove(start, forward, distance, atomic) : raw;
            },
        });
        for (const [key, value] of Object.entries({lineWrapping: input.lineHeight != null,
            defaultLineHeight: input.lineHeight, documentTop: input.documentTop})) Object.defineProperty(view, key, {value});
        const steps = keys.map(([key, code, mods]) => {
            let stopped = false;
            const before = view.state;
            accepted = tr = undefined;
            calls = [];
            ms += 1_000;
            const handled = runScopeHandlers(view, {key, keyCode: code, ctrlKey: mods.includes('c'),
                metaKey: mods.includes('m'), shiftKey: mods.includes('s'), stopPropagation() { stopped = true; }}, 'editor');
            const {state} = view;
            return {key, code, mods, handled, stopped, accepted: accepted ?? null, calls,
                doc: JSON.stringify(state.doc.toJSON()), selection: state.selection.ranges.map(range), main: state.selection.mainIndex,
                history: JSON.stringify(state.toJSON(fields).history), depths: [commands.undoDepth(state), commands.redoDepth(state)],
                tx: tr ? {changes: JSON.stringify(tr.changes.toJSON()), inverse: JSON.stringify(tr.changes.invert(before.doc).toJSON()),
                    event: tr.annotation(Transaction.userEvent), scroll: tr.scrollIntoView, selectionSet: !!tr.selection} : null};
        });
        assert.equal(nextMove, moves.length);
        console.log(JSON.stringify({...input, platform, doc: JSON.stringify(lines), selection: state.selection.ranges.map(range), steps}));
    }
}
