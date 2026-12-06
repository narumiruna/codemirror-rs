// From the repo root: node crates/autocomplete/tests/fixtures/completion_source_removal_utf16.mjs <archive directory>
import assert from 'node:assert/strict';
import {appendFileSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {fileURLToPath} from 'node:url';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'completion-removal-pins-'));
try {
    const pins = pinnedModules(process.argv[2], root, {offline: true});
    const ac = '@codemirror/autocomplete', state = '@codemirror/state', view = '@codemirror/view';
    for (const [name, expected] of [[ac, '6.20.4'], [state, '6.7.6'], [view, '6.44.0']]) {
        const {version, integrity} = pins.pins.get(name);
        assert.equal(version, expected);
        console.log(`# ${name} ${version} ${integrity}`);
    }
    appendFileSync(fileURLToPath(pins.install(ac).url), '\nexport {completionPlugin};\n');
    await run(await pins.load(ac), await pins.load(state), await pins.load(view));
} finally {
    rmSync(root, {recursive: true, force: true});
}

async function run({autocompletion, completionPlugin, completionStatus, currentCompletions, startCompletion},
    {Compartment, EditorState}, {ViewUpdate}) {
    const start = [[0, 'start'], [50, 'poll']];
    const removed = [...start, [51, 'sources', '-']];
    const readded = [...removed, [52, 'sources', 'a']];
    const cases = [
        // A result delivered while unregistered must not reopen completion.
        ['reply while absent', 'a', [...removed, [52, 'reply', 0], [53, 'sources', 'a'],
            [54, 'start'], [104, 'poll'], [105, 'reply', 1]]],
        // The same function still owns the running query when registered again.
        ['re-add while running', 'a', [...readded, [53, 'type'], [180, 'poll'], [181, 'reply', 0],
            [182, 'reply', 1]]],
        ['re-add while idle', 'a', [...readded, [53, 'reply', 0]]],
        ['edit while absent', 'a', [...removed, [52, 'type'], [53, 'sources', 'a'], [54, 'reply', 0]]],
        ['replace while running', 'a', [...start, [51, 'sources', 'b'], [52, 'reply', 0],
            [167, 'poll'], [168, 'poll'], [169, 'reply', 1]]],
        // A reset cancels even an absent provider. Its late reply cannot affect
        // a fresh request for that same provider.
        ['reset while absent', 'a', [...removed, [52, 'move'], [53, 'sources', 'a'], [54, 'start'],
            [104, 'poll'], [105, 'reply', 0], [106, 'reply', 1]]],
        // An unregistered request still counts toward the batch's wait time.
        ['wait for removed peer', 'ab', [...start, [51, 'sources', 'b'], [52, 'reply', 1], [53, 'reply', 0],
            [65, 'poll']]],
        ['publish before removed peer settles', 'ab', [...start, [51, 'sources', 'b'], [52, 'reply', 1],
            [65, 'poll'], [66, 'reply', 0]]],
    ];
    const emit = (...fields) => console.log(fields.join('\t'));
    console.log('# ms action arg next-deadline status labels events');
    for (const [name, initial, actions] of cases) {
        emit('case', name, initial);
        const requests = [], events = [], timers = new Map();
        let now = 0, timerId = 0;
        const sources = Object.fromEntries([...'ab'].map(id => [id, context => new Promise(resolve => {
            const i = requests.length;
            requests.push({id, context, resolve});
            events.push(`call:${i}:${id}:${now}:${context.pos}:${+context.explicit}`);
            context.addEventListener('abort', () => events.push(`abort:${i}:${now}`));
        })]));
        const slot = new Compartment();
        const registrations = ids => [...ids].filter(id => id !== '-').map(id =>
            EditorState.languageData.of(() => [{autocomplete: sources[id]}]));
        const view = {
            state: EditorState.create({doc: '😀f', selection: {anchor: 3}, extensions: [
                autocompletion({activateOnTypingDelay: 117, updateSyncTime: 13, compareCompletions: () => 0}),
                slot.of(registrations(initial)),
            ]}),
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
                if (action === 'start') {
                    assert.ok(startCompletion(view));
                } else if (action === 'sources') {
                    view.dispatch({effects: slot.reconfigure(registrations(arg))});
                } else if (action === 'move') {
                    view.dispatch({selection: {anchor: 2}});
                } else if (action === 'type') {
                    const pos = view.state.selection.main.head;
                    view.dispatch({changes: {from: pos, insert: 'o'}, selection: {anchor: pos + 1},
                        userEvent: 'input.type'});
                } else if (action === 'reply') {
                    const {context, id, resolve} = requests[arg];
                    events.push(`reply:${arg}:${+context.aborted}`);
                    resolve({from: 2, filter: false, options: [{label: `${id}${arg}`}]});
                    await Promise.resolve();
                } else {
                    assert.equal(action, 'poll');
                }
                emit(at, action, arg, next()?.[1].due ?? '-', completionStatus(view.state) ?? 'inactive',
                    currentCompletions(view.state).map(item => item.label).join(',') || '-',
                    events.splice(0).join(',') || '-');
            }
        } finally {
            Date.now = realNow;
            Object.assign(globalThis, {setTimeout, clearTimeout});
        }
    }
}
