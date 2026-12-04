// node utf16_basic_setup_keys.mjs <local-archive-dir> <linux|mac>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 4);
const archives = resolve(process.argv[2]);
const platform = process.argv[3];
assert.ok(['linux', 'mac'].includes(platform));
const mac = platform === 'mac';
Object.defineProperty(globalThis, 'navigator', {value: {platform: mac ? 'MacIntel' : 'Linux x86_64',
    userAgent: '', vendor: ''}});
const scratch = mkdtempSync(join(tmpdir(), 'utf16-basic-setup-keys.'));
const originalNow = Date.now;
try {
    const {load, pins} = pinnedModules(archives, scratch);
    // Require the complete local closure before the loader can attempt a download.
    for (const name of ['codemirror', '@codemirror/autocomplete', '@codemirror/commands', '@codemirror/language',
        '@codemirror/lint', '@codemirror/search', '@codemirror/state', '@codemirror/streamparser', '@codemirror/view',
        '@lezer/common', '@lezer/highlight', '@lezer/lr', '@marijn/find-cluster-break', 'crelt', 'style-mod', 'w3c-keyname']) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${pins.get(name).version}.tgz`);
        assert.ok(existsSync(file), `missing local archive: ${file}`);
    }
    const {basicSetup, minimalSetup} = await load('codemirror');
    const {EditorSelection, EditorState, Prec, Text, Transaction} = await load('@codemirror/state');
    const {EditorView, keymap, runScopeHandlers} = await load('@codemirror/view');
    const {cursorDocEnd, redoDepth, undoDepth} = await load('@codemirror/commands');
    const {foldKeymap, foldService, foldedRanges} = await load('@codemirror/language');
    const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
    const pairDoc = Text.of(['\ud800😀[]', 'prefix ()\udc00']);
    const foldDoc = Text.of(['{', '😀\ud800', '}', '[', '\udc00', ']', 'tail']);
    const backspace = ['Backspace', 8, ''];
    // Non-US reported names exercise the fallback to the legacy bracket key code.
    const fold = mac ? ['“', 219, 'am'] : ['{', 219, 'cs'];
    const unfold = mac ? ['‘', 221, 'am'] : ['}', 221, 'cs'];
    const foldAll = ['[', 219, 'ac'], unfoldAll = [']', 221, 'ac'];
    const undo = ['z', 90, mac ? 'm' : 'c'];
    const redo = mac ? ['Z', 90, 'ms'] : ['y', 89, 'c'];
    for (const [name, events] of [
        ['pair', [backspace, undo, redo]], ['mismatch', [backspace]],
        ['read-only', [backspace]], ['shift', [['Backspace', 8, 's']]],
        ['minimal-pair', [backspace]], ['higher', [backspace]], ['lower', [backspace]],
        ['folds', [fold, unfold, foldAll, unfoldAll, unfold,
            mac ? ['{', 219, 'cs'] : ['“', 219, 'am']]],
        ['fold-higher', [fold]], ['duplicate-decline', [fold]], ['minimal-fold', [fold, foldAll, unfoldAll]],
    ]) {
        const isFold = ['folds', 'fold-higher', 'duplicate-decline', 'minimal-fold'].includes(name);
        const doc = isFold ? foldDoc : pairDoc;
        const heads = isFold ? [0, doc.line(4).from] : [4, doc.line(2).from + (name === 'mismatch' ? 7 : 8)];
        const chosen = name.startsWith('minimal-') ? heads.slice(0, 1) : heads;
        const selection = EditorSelection.create(chosen.map(pos => EditorSelection.cursor(pos, -1, 2, 19.5)), chosen.length - 1);
        const extensions = name.startsWith('minimal-') ? [minimalSetup] : [basicSetup, basicSetup];
        let lookups, probes, tx;
        if (isFold) extensions.push(foldService.of((state, from, to) => {
            probes.push([from, to]);
            if (name === 'duplicate-decline') return null;
            for (const n of [1, 4]) {
                const line = state.doc.line(n);
                if (from === line.from && to === line.to) return {from: to, to: state.doc.line(n + 2).from};
            }
            return null;
        }));
        if (name === 'duplicate-decline') extensions.push(Prec.high(keymap.of([foldKeymap[0], foldKeymap[0]])));
        if (name === 'fold-higher') extensions.push(Prec.high(keymap.of([{...foldKeymap[0], run: cursorDocEnd}])));
        if (name === 'read-only') extensions.push(EditorState.readOnly.of(true));
        if (name === 'higher' || name === 'lower') {
            const group = keymap.of([{key: 'Backspace', run: cursorDocEnd, stopPropagation: true}]);
            extensions.push(name === 'higher' ? Prec.high(group) : Prec.low(group));
        }
        let state = EditorState.create({doc, selection, extensions});
        const folds = () => {
            const ranges = [];
            foldedRanges(state).between(0, state.doc.length, (from, to) => { ranges.push([from, to]); });
            return ranges;
        };
        const snapshot = () => ({lines: state.doc.toJSON().map(units), main: state.selection.mainIndex,
            ranges: state.selection.ranges.map(r => [r.anchor, r.head, r.assoc, r.bidiLevel, r.goalColumn ?? null]),
            history: [undoDepth(state), redoDepth(state)], folds: folds()});
        const initial = snapshot();
        let blocks;
        const view = {get state() { return state; },
            lineBlockAt(pos) {
                lookups.push(pos);
                const [from, to] = blocks.find(([from, to]) => from <= pos && pos <= to);
                return {from, to};
            },
            dispatch(spec) {
                assert.equal(tx, null);
                tx = spec instanceof Transaction ? spec : state.update(spec);
                state = tx.state;
            },
        };
        const steps = events.map(([key, keyCode, mods], i) => {
            blocks = Array.from({length: doc.lines}, (_, i) => {
                const {from, to} = doc.line(i + 1);
                return [from, to];
            });
            for (const [start, end] of folds()) {
                const first = blocks.findIndex(([from, to]) => from <= start && start <= to);
                const last = blocks.findIndex(([from, to]) => from <= end && end <= to);
                blocks.splice(first, last - first + 1, [blocks[first][0], blocks[last][1]]);
            }
            lookups = []; probes = []; tx = null;
            let stop = false;
            const time = 100 + i * 1000;
            Date.now = () => time;
            const handled = runScopeHandlers(view, {key, keyCode, altKey: mods.includes('a'), ctrlKey: mods.includes('c'),
                metaKey: mods.includes('m'), shiftKey: mods.includes('s'), stopPropagation() { stop = true; }}, 'editor');
            const changes = [];
            tx?.changes.iterChanges((from, to, _fromB, _toB, insert) => changes.push([from, to, insert.toJSON().map(units)]));
            return {key, keyCode, mods, time, blocks: isFold ? blocks : null, lookups, probes, handled, stop,
                changes, update: tx !== null, scroll: tx?.scrollIntoView ?? null,
                event: tx?.annotation(Transaction.userEvent) ?? null,
                announcements: tx?.effects.filter(e => e.is(EditorView.announce)).map(e => units(e.value)) ?? [],
                state: snapshot()};
        });
        console.log(JSON.stringify({platform, name, initial, steps}));
    }
} finally {
    Date.now = originalNow;
    rmSync(scratch, {recursive: true, force: true});
}
