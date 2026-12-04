// node crates/parity-tests/tests/fixtures/utf16_command_keys.mjs <local-archive-dir>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const cases = [
    {name: 'filtered edit, installed replay, and selection replay', lines: ['α😀z', 'two'], head: 4,
        filter: true, keys: [['Enter', 13], ['Backspace', 8], ['z', 90, 'c'], ['Z', 90, 'cs'],
            ['Home', 36, 'c'], ['ArrowRight', 39, 's'], ['u', 85, 'c'], ['u', 85, 'a'], ['z', 90, 'c']]},
    {name: 'RTL visual extension and collapse', lines: ['אב abcd גד'], head: 2, rtl: true,
        keys: [['ArrowLeft', 37, 's'], ['ArrowLeft', 37, 's'], ['ArrowLeft', 37, 's'],
            ['ArrowRight', 39], ['ArrowLeft', 37]]},
    {name: 'read-only with existing history', lines: ['abc'], head: 1, readOnly: true, seed: '!',
        keys: [['Enter', 13], ['Backspace', 8], ['z', 90, 'c'], ['a', 65, 'c'], ['u', 85, 'c'], ['u', 85, 'a']]},
    {name: 'active JSON syntax with Shift and parent selection', lines: ['{"a": [12, 34]}'], head: 7, syntax: true,
        keys: [['ArrowRight', 39, 'as'], ['ArrowRight', 39, 'a'], ['i', 73, 'c'], ['i', 73, 'c']]},
    {name: 'measured vertical and wrapped line boundary', lines: ['  abcd', 'ef'], head: 3, measured: true,
        keys: [['End', 35], ['ArrowDown', 40, 's'], ['Home', 36], ['Home', 36]]},
    {name: 'Emacs full line edges precede standard bindings', lines: ['  abcd', 'ef'], head: 3,
        measured: true, emacs: true, keys: [['a', 65, 'c'], ['E', 69, 'cs'], ['e', 69, 'c'],
            ['A', 65, 'cs'], ['a', 65, 'c'], ['k', 75, 'c']]},
];

assert.equal(process.argv.length, 3, 'provide the local npm archives');
Object.defineProperty(globalThis, 'navigator', {value: {platform: 'Linux x86_64', userAgent: '', vendor: ''}});
const scratch = mkdtempSync(join(tmpdir(), 'utf16-command-keys.'));
const originalNow = Date.now;
try {
    const archives = resolve(process.argv[2]);
    const {load, pins} = pinnedModules(archives, scratch);
    // Complete pinned dependency closure. Check all paths before the loader,
    // which otherwise permits downloads for missing archives.
    for (const name of ['@codemirror/commands', '@codemirror/state', '@codemirror/view', '@codemirror/language',
        '@codemirror/streamparser', '@codemirror/lang-json', '@lezer/json', '@lezer/common', '@lezer/highlight',
        '@lezer/lr', '@marijn/find-cluster-break', 'crelt', 'style-mod', 'w3c-keyname']) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${pins.get(name).version}.tgz`);
        assert.ok(existsSync(file), `missing local archive: ${file}`);
    }
    const {EditorState, EditorSelection, Text, Transaction, StateEffect} = await load('@codemirror/state');
    const {EditorView, Direction, keymap, runScopeHandlers} = await load('@codemirror/view');
    const {json} = await load('@codemirror/lang-json');
    const commands = await load('@codemirror/commands');
    const extended = StateEffect.define();
    const units = str => Array.from({length: str.length}, (_, i) => str.charCodeAt(i));
    const range = r => [r.anchor, r.head, r.assoc, r.bidiLevel, r.goalColumn ?? null, r.undirectional];
    const document = state => state.doc.toJSON().map(units);

    for (const {keys, lines, ...input} of cases) {
        let accepted, tx, calls, now = 100;
        Date.now = () => now;
        const wrap = new Map();
        for (const [name, command] of Object.entries(commands)) {
            wrap.set(command, view => {
                if (!command(view)) return false;
                accepted = name;
                return true;
            });
        }
        const trace = bindings => keymap.of(bindings.map(b => ({...b, run: wrap.get(b.run), shift: wrap.get(b.shift)})));
        const extensions = [trace(commands.defaultKeymap), trace(commands.historyKeymap), commands.history(),
            EditorState.readOnly.of(!!input.readOnly),
            EditorState.transactionExtender.of(() => ({effects: extended.of(true)}))];
        if (input.emacs) extensions.unshift(trace(commands.emacsStyleKeymap));
        if (input.filter) extensions.push(EditorState.changeFilter.of(tr => !tr.docChanged || tr.isUserEvent('input')));
        if (input.syntax) extensions.push(json());
        const state = EditorState.create({doc: Text.of(lines), selection: {anchor: input.head}, extensions});
        const view = Object.assign(Object.create(EditorView.prototype), {
            viewState: {state: input.seed ? state.update({changes: {from: state.doc.length, insert: input.seed}}).state : state},
            bidiCache: [],
            textDirectionAt: () => input.rtl ? Direction.RTL : Direction.LTR,
            dispatch: spec => {
                assert.equal(tx, undefined);
                tx = spec instanceof Transaction ? spec : view.state.update(spec);
                view.viewState.state = tx.state;
                view.bidiCache = [];
            },
            moveByChar(start, forward) {
                const target = EditorView.prototype.moveByChar.call(this, start, forward);
                calls.push(['char', range(start), forward, range(target)]);
                return target;
            },
            lineBlockAt(head) {
                // Use hard line blocks. The measured row boundary is at 4,
                // and the vertical move ends at head 8 on the next line.
                assert(input.measured);
                const line = this.state.doc.lineAt(head);
                calls.push(['block', head, line.from, line.to]);
                return line;
            },
            moveToLineBoundary(start, forward, includeWrap = true) {
                assert(input.measured);
                const line = this.state.doc.lineAt(start.head);
                const edge = forward ? (includeWrap && start.head < 4 ? 4 : line.to) : line.from;
                const target = EditorSelection.cursor(edge, forward ? -1 : 1);
                calls.push(['boundary', range(start), forward, includeWrap, range(target)]);
                return target;
            },
            moveVertically(start, forward, distance) {
                assert(input.measured);
                const target = EditorSelection.cursor(8, -1, undefined, 25.5);
                calls.push(['vertical', range(start), forward, distance ?? null, range(target)]);
                return target;
            },
        });
        const steps = keys.map(([key, code, mods = '']) => {
            now += 1000;
            let stopped = false;
            accepted = tx = undefined;
            calls = [];
            const handled = runScopeHandlers(view, {
                key, keyCode: code, ctrlKey: mods.includes('c'), altKey: mods.includes('a'),
                shiftKey: mods.includes('s'), stopPropagation() { stopped = true; },
            }, 'editor');
            const state = view.state;
            return {key, code, mods, accepted: accepted ?? null, handled, stopped, calls,
                doc: document(state), selection: state.selection.ranges.map(range), main: state.selection.mainIndex,
                history: state.toJSON({history: commands.historyField}).history,
                depths: [commands.undoDepth(state), commands.redoDepth(state)],
                tx: tx ? {changes: tx.changes.toJSON(), selectionSet: !!tx.selection,
                    scroll: tx.scrollIntoView, event: tx.annotation(Transaction.userEvent) ?? null,
                    extended: tx.effects.filter(e => e.is(extended)).length} : null};
        });
        console.log(JSON.stringify({...input, lines: lines.map(units), steps}));
    }
} finally {
    Date.now = originalNow;
    rmSync(scratch, {recursive: true, force: true});
}
