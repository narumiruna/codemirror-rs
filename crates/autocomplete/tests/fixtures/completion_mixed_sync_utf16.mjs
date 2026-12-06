// Run: node crates/autocomplete/tests/fixtures/completion_mixed_sync_utf16.mjs <archive directory>
import assert from 'node:assert/strict';
import {appendFileSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {fileURLToPath} from 'node:url';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'completion-mixed-sync-pins-'));
try {
    const pins = pinnedModules(process.argv[2], root, {offline: true});
    const ac = '@codemirror/autocomplete', state = '@codemirror/state', view = '@codemirror/view';
    for (const [name, expected] of [[ac, '6.20.4'], [state, '6.7.6'], [view, '6.44.0']]) {
        const {version, integrity} = pins.pins.get(name);
        assert.equal(version, expected);
        console.log(`# ${name} ${version} ${integrity}`);
    }
    // Use the real state field, plugin, Promise queue, and commands without a DOM.
    appendFileSync(fileURLToPath(pins.install(ac).url), '\nexport {completionPlugin, completionState};\n');
    await run(await pins.load(ac), await pins.load(state), await pins.load(view));
} finally {
    rmSync(root, {recursive: true, force: true});
}

async function run({autocompletion, completionPlugin, completionState, completionStatus,
    selectedCompletionIndex, setSelectedCompletion, startCompletion, closeCompletion, acceptCompletion},
    {EditorState, Text}, {ViewUpdate}) {
    const start = [[0, 'start'], [49, 'poll'], [50, 'poll']];
    const cases = [
        ['last-reply', 'dsb', [...start, [51, 'pick'], [59, 'type'], [60, 'reply', 0], [66, 'pick'], [67, 'pick']]],
        ['timer', 'bsd', [...start, [58, 'type'], [62, 'poll'], [63, 'poll'], [68, 'miss', 0], [70, 'pick']]],
        ['only-sync-misses', 'md', [...start, [62, 'poll'], [63, 'poll'], [65, 'reply', 0]]],
        ['sync-retry', 'ds', [...start, [59, 'type'], [60, 'reply', 0], [63, 'poll'], [65, 'pick']]],
        ['sync-retry-slow', 'dds', [...start, [59, 'type'], [60, 'reply', 1], [63, 'poll'],
            [66, 'type'], [75, 'poll'], [76, 'poll'], [81, 'reply', 0], [83, 'pick']]],
        ['miss-reuse', 'md', [...start, [52, 'type'], [63, 'poll'], [68, 'reply', 0], [184, 'poll'], [185, 'poll']]],
        ['reset', 'sd', [...start, [52, 'move'], [58, 'reply', 0], [63, 'poll']]],
        ['restart', 'sd', [...start, [52, 'start'], [57, 'reply', 0], [62, 'reply', 1], [63, 'poll']]],
        ['dismiss', 'sd', [...start, [52, 'close'], [57, 'reply', 0], [63, 'poll']]],
        ['all-sync', 'bms', [...start, [51, 'pick']]],
        ['selection-pending', 'bd', [...start, [63, 'poll'], [64, 'type'], [65, 'type'],
            [66, 'select', '1'], [67, 'select', '1'], [68, 'select', '3'], [69, 'select', '-1'],
            [70, 'select', '-1'], [71, 'select', '1,-1'], [187, 'poll'], [188, 'poll'], [189, 'reply', 0], [190, 'pick']]],
        ...['selection-ready', 'selection-no-default'].map(name =>
            [name, 'b', [...start, [51, 'select', '1'], [52, 'type'], [53, 'back'], [58, 'pick']]]),
    ];
    const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i).toString(16)).join('.') || '-';
    const emit = (...fields) => console.log(fields.join('\t'));
    console.log('# ms action arg next status list selected caret doc rows handled events');
    for (const [name, kinds, actions] of cases) {
        emit('case', name, kinds);
        const pending = [], events = [], timers = new Map(), publishedRanges = new WeakMap();
        let now = 0, timerId = 0, serial = 0;
        function result(id, call, kind) {
            const tag = `${id}:${call}`;
            const option = {label: '\ude00\ud800|\udc00\udc01\udc01' + String.fromCharCode(0xd810 + id),
                apply: 'I\ud802'};
            const stockSelection = kind === 'b' && name.startsWith('selection-');
            const base = {
                from: 2,
                options: stockSelection ? ['\udc02a', '\udc01\udc01b', '\udc01\udc01c'].map((tail, index) => ({
                    label: '\ude00\ud800|\udc00' + tail, apply: String.fromCharCode(0xd803 + index),
                })) : [option],
                validFor(text, from, to, state) {
                    events.push(`valid:${tag}:${from}:${to}:${state.selection.main.head}:${units(text)}`);
                    return stockSelection ? to <= 6 : !(name.startsWith('sync-retry') && kind === 's' && to === 6);
                },
            };
            if (kind === 'b') return base;
            option.displayLabel = 'L\ud811\udc11';
            return {...base,
                map(value, changes) {
                    events.push(`map:${tag}:${changes.length}:${changes.newLength}`);
                    return value;
                },
                getMatch(item, match) {
                    events.push(`match:${tag}:${units(item.label)}:${match.join('.')}`);
                    return [1, 2];
                },
            };
        }
        const sources = [...kinds].map((kind, id) => context => {
            const call = serial++;
            events.push(`call:${id}:${call}:${now}:${context.pos}:${+context.explicit}:${units(context.state.sliceDoc())}`);
            if (kind === 'm') return null;
            if (kind !== 'd') return result(id, call, kind);
            return new Promise(resolve => {
                pending.push({id, call, context, resolve});
                const request = pending.at(-1);
                context.addEventListener('abort', () => {
                    if (!request.delivered) events.push(`abort:${call}:${now}`);
                });
            });
        });
        const view = {
            state: EditorState.create({doc: Text.of(['x😀', '\udc00z']), selection: {anchor: 5},
                extensions: [EditorState.lineSeparator.of('\ud800|'), autocompletion({override: sources,
                    filterStrict: true, interactionDelay: 7, activateOnTypingDelay: 117, updateSyncTime: 13,
                    selectOnOpen: name !== 'selection-no-default', compareCompletions: () => 0})]}),
            dispatch(spec) {
                const tr = this.state.update(spec);
                const update = ViewUpdate.create(this, tr.state, [tr]);
                this.state = tr.state;
                plugin.update(update);
            },
        };
        const plugin = completionPlugin.create(view);
        const {setTimeout, clearTimeout} = globalThis;
        const realNow = Date.now;
        Date.now = () => now;
        globalThis.setTimeout = (run, delay) => {
            timers.set(++timerId, {due: now + delay, run});
            return timerId;
        };
        globalThis.clearTimeout = id => timers.delete(id);
        const advance = async at => {
            for (;;) {
                const [timer] = [...timers].sort((a, b) => a[1].due - b[1].due);
                if (!timer || timer[1].due > at) break;
                const [id, {due, run}] = timer;
                timers.delete(id);
                now = due;
                run();
                await Promise.resolve();
            }
        };
        try {
            for (const [at, action, arg = '-'] of actions) {
                await advance(at);
                now = at;
                const pos = view.state.selection.main.head;
                const previousRows = view.state.field(completionState).open?.options;
                let handled = '-';
                if (action === 'type') {
                    view.dispatch({changes: {from: pos, insert: '\udc01'}, selection: {anchor: pos + 1},
                        userEvent: 'input.type'});
                } else if (action === 'back') {
                    view.dispatch({changes: {from: pos - 1, to: pos}, selection: {anchor: pos - 1},
                        userEvent: 'delete.backward'});
                } else if (action === 'select') {
                    view.dispatch({effects: arg.split(',').map(index => setSelectedCompletion(Number(index)))});
                } else if (action === 'start') {
                    assert.ok(startCompletion(view));
                } else if (action === 'close') {
                    assert.ok(closeCompletion(view));
                } else if (action === 'move') {
                    view.dispatch({selection: {anchor: 2}});
                } else if (action === 'pick') {
                    handled = +acceptCompletion(view);
                } else if (action === 'reply' || action === 'miss') {
                    const request = pending[arg], {id, call, context, resolve} = request;
                    events.push(`reply:${call}:${+context.aborted}`);
                    request.delivered = true;
                    resolve(action === 'miss' ? null : result(id, call, 'd'));
                    // Nested microtasks can settle a sync retry started by publication.
                    await Promise.resolve();
                    await Promise.resolve();
                } else {
                    assert.equal(action, 'poll');
                }
                const field = view.state.field(completionState);
                if (name.startsWith('selection-') && ['select', 'type', 'back'].includes(action))
                    events.push(`same-list:${+(previousRows === field.open?.options)}`);
                const rows = field.open?.options.map(row => {
                    if (!publishedRanges.has(row)) {
                        const {from, to} = field.active.find(a => a.source === row.source);
                        publishedRanges.set(row, `${from}:${to}`);
                    }
                    return [publishedRanges.get(row), units(row.completion.label), row.match.join('.')].join(':');
                });
                const publish = (plugin.running.some(q => q.done !== undefined) || field.open?.disabled)
                    ? timers.get(plugin.debounceAccept)?.due : undefined;
                const due = [timers.get(plugin.debounceUpdate)?.due, publish].filter(x => x !== undefined);
                emit(at, action, arg, due.length ? Math.min(...due) : '-', completionStatus(view.state) ?? 'inactive',
                    field.open ? field.open.disabled ? 'disabled' : 'ready' : '-',
                    selectedCompletionIndex(view.state) ?? '-', view.state.selection.main.head, units(view.state.sliceDoc()),
                    rows?.join(',') || '-', handled, events.splice(0).join(',') || '-');
            }
        } finally {
            Date.now = realNow;
            Object.assign(globalThis, {setTimeout, clearTimeout});
        }
    }
}
