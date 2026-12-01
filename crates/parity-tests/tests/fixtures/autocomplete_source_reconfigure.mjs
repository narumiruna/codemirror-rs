// Capture with capture_browser_fixture.mjs and @codemirror/autocomplete.
import {Compartment} from '@codemirror/state';
import {EditorView} from '@codemirror/view';
import {autocompletion, completionStatus, currentCompletions, startCompletion} from '@codemirror/autocomplete';

const typingDelay = 117;
const rows = [];
const cases = [
    ['same while typing is queued', 'ab', [[0, 'type', 'f'], [37, 'sources', 'ab'], [117, 'poll'], [154, 'poll']]],
    ['same while explicit start is queued', 'ab', [[0, 'start'], [37, 'sources', 'ab'], [50, 'poll'], [87, 'poll']]],
    ['reordered', 'ab', [[0, 'type', 'f'], [37, 'sources', 'ba'], [117, 'poll'], [154, 'poll']]],
    ['replaced', 'ab', [[0, 'type', 'f'], [37, 'sources', 'ac'], [117, 'poll'], [154, 'poll']]],
    ['same after a late empty reply', 'a', [[0, 'type', 'f'], [117, 'poll'], [127, 'type', 'o'],
        [137, 'empty'], [154, 'sources', 'a'], [271, 'poll'], [290, 'type', 'o'], [407, 'poll']]],
];
for (const [name, initial, actions] of cases) {
    const timers = new Map(), calls = [], steps = [];
    const schedule = globalThis.setTimeout, cancel = globalThis.clearTimeout;
    let now = 0, timerId = 1_000_000_000, resolveEmpty;
    globalThis.setTimeout = (callback, delay, ...args) => {
        if (delay !== typingDelay && delay !== 50) return schedule(callback, delay, ...args);
        const id = timerId++;
        timers.set(id, {due: now + delay, run: () => callback(...args)});
        return id;
    };
    globalThis.clearTimeout = id => {
        if (id >= 1_000_000_000) timers.delete(id);
        else cancel(id);
    };
    const sources = Object.fromEntries([...'abc'].map(id => [id, context => {
        calls.push([id, now, context.state.doc.toString(), context.explicit]);
        if (initial === 'a' && calls.length === 1) {
            return new Promise(resolve => { resolveEmpty = resolve; });
        }
        return {from: 2, options: [{label: `foobar-${id}`}]};
    }]));
    const config = new Compartment();
    const extension = ids => autocompletion({activateOnTypingDelay: typingDelay,
        override: [...ids].map(id => sources[id])});
    const view = new EditorView({doc: 'é ', selection: {anchor: 2}, parent: document.body,
        extensions: config.of(extension(initial))});
    try {
        for (const [at, action, value] of actions) {
            for (;;) {
                const next = [...timers].sort(([, a], [, b]) => a.due - b.due)[0];
                if (!next || next[1].due > at) break;
                const [id, timer] = next;
                now = timer.due;
                timers.delete(id);
                timer.run();
                await Promise.resolve();
            }
            now = at;
            if (action === 'type') {
                const from = view.state.selection.main.head;
                view.dispatch({changes: {from, insert: value}, selection: {anchor: from + value.length},
                    userEvent: 'input.type'});
            } else if (action === 'start') {
                startCompletion(view);
            } else if (action === 'sources') {
                view.dispatch({effects: config.reconfigure(extension(value))});
            } else if (action === 'empty') {
                resolveEmpty(null);
                await Promise.resolve();
            }
            steps.push({deadline: [...timers.values()][0]?.due ?? null, status: completionStatus(view.state),
                labels: currentCompletions(view.state).map(item => item.label), calls: calls.slice()});
        }
        rows.push({name, initial, actions, typingDelay, steps});
    } finally {
        view.destroy();
        globalThis.setTimeout = schedule;
        globalThis.clearTimeout = cancel;
    }
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
