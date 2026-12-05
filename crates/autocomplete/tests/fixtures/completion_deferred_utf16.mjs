// Run from the repo root: node crates/autocomplete/tests/fixtures/completion_deferred_utf16.mjs <archive directory>
import assert from 'node:assert/strict';
import {appendFileSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {fileURLToPath} from 'node:url';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'completion-deferred-pins-'));
try {
    const pins = pinnedModules(process.argv[2], root, {offline: true});
    const ac = '@codemirror/autocomplete', state = '@codemirror/state', view = '@codemirror/view';
    for (const [name, expected] of [[ac, '6.20.4'], [state, '6.7.6'], [view, '6.44.0']]) {
        const {version, integrity} = pins.pins.get(name);
        assert.equal(version, expected);
        console.log(`# ${name} ${version} ${integrity}`);
    }
    // Expose the real plugin factory and field. Do not inject source results.
    appendFileSync(fileURLToPath(pins.install(ac).url), '\nexport {completionPlugin, completionState};\n');
    await run(await pins.load(ac), await pins.load(state), await pins.load(view));
} finally {
    rmSync(root, {recursive: true, force: true});
}

async function run({autocompletion, completionPlugin, completionState, completionStatus,
    currentCompletions, startCompletion, closeCompletion, acceptCompletion}, {EditorState, Text}, {ViewUpdate}) {
    const start = [[0, 'start'], [50, 'poll']];
    const close = [...start, [55, 'close'], [56, 'close']];
    const restart = [...close, [60, 'start'], [160, 'poll']];
    const cases = [
        ['reuse', 0, [[0, 'type', 'f'], [99, 'poll'], [100, 'poll'], [101, 'type', 'o'],
            [102, 'type', 'o'], [103, 'back'], [104, 'reply', 0], [105, 'accept']]],
        ['retry', 0, [[0, 'start'], [49, 'poll'], [50, 'poll'], [51, 'type', 'x'],
            [52, 'type', 'y'], [53, 'reply', 0], [54, 'fresh', 1]]],
        ['abort-on-change', 1, [[0, 'type', 'f'], [100, 'poll'], [101, 'type', 'x'],
            [200, 'poll'], [201, 'poll'], [202, 'fresh', 1], [203, 'reply', 0]]],
        ['reset', 0, [[0, 'start'], [50, 'poll'], [51, 'move'], [52, 'reply', 0]]],
        ['miss', 0, [[0, 'start'], [50, 'poll'], [51, 'miss', 0]]],
        ['close-running', 0, [...close, [160, 'poll'], [161, 'reply', 0]]],
        ['close-restart', 0, [...restart, [161, 'reply', 0], [162, 'fresh', 1]]],
        ['close-restart-empty', 0, [...restart, [161, 'miss', 0], [261, 'poll'],
            [262, 'type-unit', 'dc01'], [311, 'poll'], [312, 'poll'], [313, 'fresh', 1]]],
        ['close-type', 0, [...close, [60, 'type-unit', 'dc01'], [160, 'poll'],
            [161, 'reply', 0], [162, 'fresh', 1]]],
        ['close-type-abort', 1, [...close, [60, 'type-unit', 'dc01'], [159, 'poll'], [160, 'poll'],
            [161, 'reply', 0], [162, 'fresh', 1]]],
        ['close-move', 0, [...close, [60, 'move'], [160, 'poll'], [161, 'reply', 0]]],
        ['close-before-timer', 0, [[0, 'start'], [1, 'close'], [2, 'close'], [102, 'poll'],
            [103, 'type-unit', 'dc01'], [152, 'poll'], [153, 'poll'], [154, 'fresh', 0]]],
    ];
    const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i).toString(16)).join('.');
    const emit = (...fields) => console.log(fields.join('\t'));
    const base = '\ude00\ud800|\udc00';
    console.log('# ms action arg deadline status caret doc rows events');
    for (const [name, onDocChange, actions] of cases) {
        emit('case', name, onDocChange);
        const requests = [], events = [], timers = new Map();
        let now = 0, timerId = 0;
        const source = context => new Promise(resolve => {
            const id = requests.length;
            requests.push({context, resolve});
            events.push(`call:${id}:${now}:${context.pos}:${+context.explicit}:${units(context.state.sliceDoc())}`);
            context.addEventListener('abort', () => events.push(`abort:${id}:${now}`), {onDocChange});
        });
        const view = {
            state: EditorState.create({doc: Text.of(['x\ud83d\ude00', '\udc00z']), selection: {anchor: 5},
                extensions: [EditorState.lineSeparator.of('\ud800|'), autocompletion({override: [source],
                    filterStrict: true, interactionDelay: 0})]}),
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
                if (action === 'type' || action === 'type-unit') {
                    const insert = action === 'type' ? arg : String.fromCharCode(parseInt(arg, 16));
                    view.dispatch({changes: {from: pos, insert}, selection: {anchor: pos + 1},
                        userEvent: action === 'type' ? 'input.type.compose' : 'input.type'});
                } else if (action === 'back') {
                    view.dispatch({changes: {from: pos - 1, to: pos}, selection: {anchor: pos - 1},
                        userEvent: 'delete.backward'});
                } else if (action === 'start') {
                    assert.ok(startCompletion(view));
                } else if (action === 'close') {
                    events.push(`close:${+closeCompletion(view)}`);
                } else if (action === 'move') {
                    view.dispatch({selection: {anchor: 2}});
                } else if (action === 'accept') {
                    assert.ok(acceptCompletion(view));
                } else if (['reply', 'fresh', 'miss'].includes(action)) {
                    const {context, resolve} = requests[arg];
                    events.push(`reply:${arg}:${+context.aborted}`);
                    resolve(action === 'miss' ? null : action === 'fresh' ? {
                        from: 1, to: context.pos + 1, options: [{label: '\ud801!'}], filter: false,
                    } : {
                        from: 2, options: [{label: base + 'foo', apply: 'I\ud801'}],
                        validFor(text, from, to, state) {
                            events.push(`valid:${from}:${to}:${state.selection.main.head}:${units(text)}`);
                            return text.startsWith(base) && /^(f(o(o)?)?)?$/.test(text.slice(base.length));
                        },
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
                emit(at, action, arg, next()?.[1].due ?? '-', completionStatus(view.state) ?? 'inactive',
                    view.state.selection.main.head, units(view.state.sliceDoc()), rows.join(',') || '-',
                    events.splice(0).join(',') || '-');
            }
        } finally {
            Date.now = realNow;
            Object.assign(globalThis, {setTimeout, clearTimeout});
        }
    }
}
