// Run from the repo root: node crates/autocomplete/tests/fixtures/completion_sync_time_utf16.mjs <archive directory>
import assert from 'node:assert/strict';
import {appendFileSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {fileURLToPath} from 'node:url';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'completion-sync-time-pins-'));
try {
    const pins = pinnedModules(process.argv[2], root, {offline: true});
    const ac = '@codemirror/autocomplete', state = '@codemirror/state', view = '@codemirror/view';
    for (const [name, expected] of [[ac, '6.20.4'], [state, '6.7.6'], [view, '6.44.0']]) {
        const {version, integrity} = pins.pins.get(name);
        assert.equal(version, expected);
        console.log(`# ${name} ${version} ${integrity}`);
    }
    // Expose the real plugin factory and field; all providers return real Promises.
    appendFileSync(fileURLToPath(pins.install(ac).url), '\nexport {completionPlugin, completionState};\n');
    await run(await pins.load(ac), await pins.load(state), await pins.load(view));
} finally {
    rmSync(root, {recursive: true, force: true});
}

async function run({autocompletion, completionPlugin, completionState, completionStatus,
    currentCompletions, startCompletion, closeCompletion}, {EditorState, Text}, {ViewUpdate}) {
    const start = [[0, 'start'], [49, 'poll'], [50, 'poll']];
    const initial = [...start, [51, 'reply', 0], [52, 'reply', 1]];
    const cases = [
        ['deadline', 13, 3, [...start, [51, 'reply', 2], [55, 'reply', 0], [62, 'type', 'dc01'],
            [63, 'poll'], [64, 'poll'], [70, 'miss', 1]]],
        ['last-settles', 13, 2, [...start, [51, 'reply', 1], [53, 'type', 'dc01'],
            [54, 'reply', 0], [64, 'poll']]],
        ['early-empty', 13, 2, [...start, [51, 'miss', 1], [63, 'poll'], [64, 'poll'], [70, 'reply', 0]]],
        ['disabled-refresh', 13, 2, [...initial, [53, 'type', 'dc01'], [169, 'poll'],
            [170, 'poll'], [182, 'poll'], [183, 'poll'], [184, 'reply', 2]]],
        ['disabled-early', 13, 2, [...initial, [53, 'type', 'dc01'], [170, 'poll'],
            [172, 'miss', 2], [183, 'poll']]],
        ['disabled-rearm', 13, 2, [...start, [51, 'reply', 0], [64, 'poll'], [65, 'type', 'dc01'],
            [66, 'reply', 1], [182, 'poll'], [183, 'poll'], [184, 'reply', 2]]],
        ['disabled-tie', 13, 3, [...start, [51, 'reply', 0], [64, 'poll'], [65, 'type', 'dc01'],
            [169, 'reply', 1], [181, 'poll'], [182, 'poll'], [183, 'reply', 3], [184, 'reply', 2]]],
        ['reset', 13, 2, [...start, [51, 'reply', 1], [52, 'move'], [53, 'reply', 0], [64, 'poll']]],
        ['disabled-overlap', 200, 3, [...start, [51, 'reply', 0], [251, 'poll'], [252, 'type', 'dc01'],
            [360, 'reply', 1], [369, 'poll'], [398, 'reply', 2], [400, 'reply', 3], [401, 'start'],
            [451, 'poll'], [455, 'reply', 4], [559, 'poll'], [560, 'poll']]],
        ['reset-overlap', 200, 2, [...start, [51, 'reply', 0], [52, 'move'], [53, 'start'],
            [103, 'poll'], [104, 'reply', 2], [105, 'reply', 1], [250, 'poll'], [251, 'poll'], [300, 'miss', 3]]],
        ['dismissed', 13, 2, [...start, [51, 'reply', 1], [52, 'close'], [53, 'reply', 0], [64, 'poll']]],
        ['dismissed-slow', 13, 2, [...start, [51, 'reply', 1], [52, 'type', 'dc01'], [53, 'close'],
            [63, 'poll'], [64, 'poll'], [65, 'reply', 0]]],
        ['publication-aborts', 13, 2, [...start, [60, 'back-steps', 50], [1040, 'miss', 0],
            [1053, 'poll'], [1054, 'reply', 1], [1170, 'poll'], [1171, 'miss', 2]]],
        ['close-cutoff', 13, 2, [...start, [60, 'back-steps', 50], [1040, 'reply', 0],
            [1051, 'close'], [1052, 'reply', 1], [1053, 'poll']]],
        ['close-at-limit', 13, 2, [...start, [60, 'back-steps', 50], [1040, 'miss', 0],
            [1050, 'close'], [1052, 'miss', 1], [1053, 'poll']]],
        ['publication-counted', 13, 2, [...start, [60, 'back-steps', 49], [1040, 'miss', 0],
            [1053, 'poll'], [1054, 'back-steps', 1], [1055, 'reply', 1]]],
        ['zero-time', 0, 2, [...start, [51, 'reply', 1], [51, 'poll'], [52, 'reply', 0]]],
    ];
    const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i).toString(16)).join('.');
    const emit = (...fields) => console.log(fields.join('\t'));
    console.log('# ms action arg query publish status list caret doc rows events');
    for (const [name, syncTime, count, actions] of cases) {
        emit('case', name, syncTime, count);
        const requests = [], events = [], timers = new Map();
        let now = 0, timerId = 0;
        const sources = Array.from({length: count}, (_, id) => context => new Promise(resolve => {
            const i = requests.length;
            requests.push({id, context, resolve});
            events.push(`call:${i}:${id}:${now}:${context.pos}:${+context.explicit}:${units(context.state.sliceDoc())}`);
            context.addEventListener('abort', () => {
                events.push(`abort:${i}:${now}`);
            });
        }));
        const view = {
            state: EditorState.create({doc: Text.of(['x😀', '\udc00z']), selection: {anchor: 5},
                extensions: [EditorState.lineSeparator.of('\ud800|'), autocompletion({override: sources,
                    filterStrict: true, interactionDelay: 0, activateOnTypingDelay: 117, updateSyncTime: syncTime,
                    compareCompletions: () => 0})]}),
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
        const next = () => [...timers].sort((a, b) => a[1].due - b[1].due)[0];
        try {
            for (const [at, action, arg = '-'] of actions) {
                for (let timer; (timer = next()) && timer[1].due <= at;) {
                    const [id, {due, run}] = timer;
                    timers.delete(id);
                    now = due;
                    run();
                    await Promise.resolve();
                }
                now = at;
                const pos = view.state.selection.main.head;
                if (action === 'type') {
                    view.dispatch({changes: {from: pos, insert: String.fromCharCode(parseInt(arg, 16))},
                        selection: {anchor: pos + 1}, userEvent: 'input.type'});
                } else if (action === 'back-steps') {
                    for (let i = 0; i < arg; i++) view.dispatch({selection: {anchor: pos}, userEvent: 'delete.backward'});
                } else if (action === 'start') {
                    assert.ok(startCompletion(view));
                } else if (action === 'close') {
                    assert.ok(closeCompletion(view));
                } else if (action === 'move') {
                    view.dispatch({selection: {anchor: 2}});
                } else if (action === 'reply' || action === 'miss') {
                    const request = requests[arg], {id, context, resolve} = request;
                    events.push(`reply:${arg}:${+context.aborted}`);
                    const original = `${id}:${arg}`;
                    resolve(action === 'miss' ? null : {
                        from: 2, options: [{label: '\ude00\ud800|\udc00\udc01' + String.fromCharCode(0xd810 + id)}],
                        validFor(text, from, to, state) {
                            events.push(`valid:${original}:${from}:${to}:${state.selection.main.head}:${units(text)}`);
                            return name !== 'last-settles' && !(name.startsWith('disabled-') && id === 0);
                        },
                        ...(name === 'last-settles' ? {
                            map(result, changes) {
                                events.push(`map:${original}:${changes.length}:${changes.newLength}`);
                                return {...result, options: [{label: result.options[0].label + '\ud820'}]};
                            },
                            update(result, from, to, context) {
                                events.push(`update:${original}:${from}:${to}:${context.pos}:${+context.explicit}:${units(context.state.sliceDoc())}`);
                                return {...result, from, to};
                            },
                        } : {}),
                    });
                    await Promise.resolve();
                } else {
                    assert.equal(action, 'poll');
                }
                const field = view.state.field(completionState);
                const rows = currentCompletions(view.state).map((item, i) => {
                    const row = field.open.options[i];
                    const {from, to} = field.active.find(a => a.source === row.source);
                    return [from, to, units(item.label), row.match.join('.') || '-'].join(':');
                });
                // startUpdate can install a disabled-list timeout without clearing the
                // previous publication timeout. Both are real callbacks on the host.
                const publication = [...timers].filter(([id]) => id !== plugin.debounceUpdate)
                    .map(([, timer]) => timer.due);
                emit(at, action, arg, timers.get(plugin.debounceUpdate)?.due ?? '-',
                    publication.length ? Math.min(...publication) : '-',
                    completionStatus(view.state) ?? 'inactive',
                    field.open ? field.open.disabled ? 'disabled' : 'ready' : '-',
                    view.state.selection.main.head, units(view.state.sliceDoc()), rows.join(',') || '-',
                    events.splice(0).join(',') || '-');
            }
        } finally {
            Date.now = realNow;
            Object.assign(globalThis, {setTimeout, clearTimeout});
        }
    }
}
