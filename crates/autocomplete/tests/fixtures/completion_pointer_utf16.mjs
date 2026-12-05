// Run from the repo root with the local archive directory as the only argument.
import assert from 'node:assert/strict';
import {appendFileSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {fileURLToPath} from 'node:url';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

// Run the stock tooltip's listener on its list nodes. No layout, browser events,
// or rendering. An old list node is not sent to the listener after replacement.
class Node {
    children = [];
    listeners = {};
    constructor(name) { this.nodeName = name.toUpperCase(); }
    appendChild(node) { this.children.push(node); node.parentNode = this; return node; }
    addEventListener(type, fn) { this.listeners[type] = fn; }
    setAttribute() {}
}

const units = text => text == null ? '-' : text.split('').map(c => c.charCodeAt(0).toString(16)).join('.');
const range = value => value ? `${value.from}:${value.to}` : '-';

async function run({acceptCompletion, autocompletion, completionPlugin, completionState, completionStatus,
    currentCompletions, pickedCompletion, startCompletion}, {EditorState}, {ViewUpdate}) {
    const cases = ['early', 'mapped', 'updated', 'empty-rank', 'pending', 'shared-live', 'shared-pending', 'stale', 'read-only'];
    const realNow = Date.now;
    const {setTimeout, clearTimeout} = globalThis;
    console.log('# case initial_range disabled keyboard current_origin_range replaced consumed edit_range caret doc event label detail apply');
    for (const name of cases) {
        const timers = new Map();
        let now = 0, timerId = 0, release, pick;
        const item = {label: 'f\ud801', detail: '\ud803', apply: '\udc01P'};
        const other = {label: 'fox'};
        const shared = name.startsWith('shared-');
        const target = name === 'pending' || name === 'stale' ? other : item;
        const first = () => ({from: 4, options: [item], filter: shared,
            ...(['updated', 'empty-rank'].includes(name) ? {
                update: (_, _from, to) => ({from: 5, to, filter: name === 'empty-rank', options: [{label: 'R'}]}),
            } : {validFor: /^fo?$/}),
        });
        const second = cx => cx.pos === 5
            ? {from: shared ? 3 : 4, options: [shared ? item : other], filter: false}
            : new Promise(resolve => { release = resolve; });
        const view = {
            state: EditorState.create({doc: '\ud800😀 f!', selection: {anchor: 5}, extensions: [
                autocompletion({override: [first, second], activateOnTypingDelay: 113,
                    updateSyncTime: 23, interactionDelay: 75, icons: false}),
                EditorState.readOnly.of(name === 'read-only'),
            ]}),
            dispatch(spec) {
                const tr = this.state.update(spec);
                const update = ViewUpdate.create(this, tr.state, [tr]);
                this.state = tr.state;
                if (tr.annotation(pickedCompletion)) pick = tr;
                plugin.update(update);
            },
        };
        const plugin = completionPlugin.create(view);
        const field = () => view.state.field(completionState);
        const active = row => field().active.find(source => source.source === row.source && source.hasResult());
        const tick = async at => {
            const [id, timer] = [...timers].find(([, timer]) => timer.at === at);
            now = at;
            timers.delete(id);
            timer.run();
            await Promise.resolve();
        };
        Date.now = () => now;
        globalThis.setTimeout = (run, delay) => {
            timers.set(++timerId, {at: now + delay, run});
            return timerId;
        };
        globalThis.clearTimeout = id => timers.delete(id);
        globalThis.document = {createElement: tag => new Node(tag), createTextNode: () => new Node('#text')};
        try {
            assert.ok(startCompletion(view));
            await tick(50);
            const initial = field().open.options;
            const index = initial.findIndex(row => row.completion === target);
            const row = initial[index];
            const initialRange = range(active(row));
            if (shared) {
                assert.equal(initial.length, 1, 'the shared item was deduplicated');
                assert.equal(row.source, second, 'the unfiltered second source won');
            }
            const tooltip = field().open.tooltip.create(view);
            now = 51;
            if (!['early', 'shared-live'].includes(name)) {
                view.dispatch({changes: {from: 5, insert: 'o'}, selection: {anchor: 6}, userEvent: 'input.type'});
                assert.equal(completionStatus(view.state), 'pending');
                assert.deepEqual(currentCompletions(view.state), []);
                assert.equal(field().open.options, initial);
            }
            const keyboard = acceptCompletion(view);
            assert.equal(keyboard, false);
            if (name === 'stale') {
                await tick(164);
                release({from: 4, options: [other], filter: false});
                await Promise.resolve();
                assert.ok(field().open.options.some(newRow => newRow.completion === target && newRow.source === row.source));
            } else if (name === 'empty-rank') {
                await tick(164);
                await tick(187);
                assert.equal(field().open.options, initial, 'an empty rerank kept the old publication');
                assert.equal(acceptCompletion(view), false);
            }
            const disabled = Boolean(field().open.disabled), replaced = field().open.options !== initial;
            assert.equal(replaced, name === 'stale');
            const originRange = range(active(row));
            let consumed = false;
            if (!replaced) {
                const li = tooltip.list.children[index];
                tooltip.dom.listeners.mousedown({target: li, preventDefault() { consumed = true; }});
            }
            let edit;
            pick?.changes.iterChanges((from, to) => { edit = {from, to}; });
            const picked = pick?.annotation(pickedCompletion);
            if (picked) assert.equal(picked, target, 'the transaction annotated the original item');
            console.log([name, initialRange, +disabled, +keyboard, originRange, +replaced, +consumed, range(edit),
                view.state.selection.main.head, units(view.state.sliceDoc()),
                pick?.isUserEvent('input.complete') ? 'input.complete' : '-', units(picked?.label), units(picked?.detail),
                units(picked?.apply)].join('\t'));
        } finally {
            Date.now = realNow;
            Object.assign(globalThis, {setTimeout, clearTimeout});
            delete globalThis.document;
        }
    }
}

const root = mkdtempSync(join(tmpdir(), 'completion-pointer-pins-'));
try {
    const pins = pinnedModules(process.argv[2], root, {offline: true});
    const ac = '@codemirror/autocomplete', state = '@codemirror/state', view = '@codemirror/view';
    for (const [name, expected] of [[ac, '6.20.4'], [state, '6.7.6'], [view, '6.44.0']]) {
        const {version, integrity} = pins.pins.get(name);
        assert.equal(version, expected);
        console.log(`# ${name} ${version} ${integrity}`);
    }
    appendFileSync(fileURLToPath(pins.install(ac).url), '\nexport {completionPlugin, completionState};\n');
    await run(await pins.load(ac), await pins.load(state), await pins.load(view));
} finally {
    rmSync(root, {recursive: true, force: true});
}
