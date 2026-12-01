// Capture with capture_browser_fixture.mjs and @codemirror/autocomplete.
import {EditorView} from '@codemirror/view';
import {autocompletion, closeCompletion, completionStatus, startCompletion} from '@codemirror/autocomplete';

const typingDelay = 117;
const rows = [];
const afterCancellation = [[100, 'poll'], [200, 'type', 'f'], [249, 'poll'], [250, 'poll'],
    [300, 'type', 'o'], [350, 'poll'], [416, 'poll'], [417, 'poll']];
const cases = [
    ['close before start timer', [[0, 'start'], [11, 'close'], ...afterCancellation]],
    ['move before start timer', [[0, 'start'], [11, 'move'], ...afterCancellation]],
    ['start timer already fired', [[0, 'start'], [50, 'poll'], [200, 'type', 'f'], [250, 'poll'], [317, 'poll']]],
    ['close an implicit request', [[0, 'type', 'f'], [11, 'close'], [200, 'type', 'o'], [250, 'poll'], [317, 'poll']]],
];
for (const [name, actions] of cases) {
    const calls = [], steps = [];
    const schedule = globalThis.setTimeout, cancel = globalThis.clearTimeout;
    let now = 0, timer, nextId = 1_000_000_000;
    globalThis.setTimeout = (callback, delay, ...args) => {
        if (delay !== typingDelay && delay !== 50) return schedule(callback, delay, ...args);
        if (timer) throw new Error('Expected one completion timer');
        timer = {id: nextId++, due: now + delay, run: () => callback(...args)};
        return timer.id;
    };
    globalThis.clearTimeout = id => {
        if (id === timer?.id) timer = undefined;
        else if (id < 1_000_000_000) cancel(id);
    };
    const view = new EditorView({doc: 'x ', selection: {anchor: 2}, parent: document.body,
        extensions: autocompletion({activateOnTypingDelay: typingDelay, override: [context => {
            calls.push([now, context.state.doc.toString(), context.pos, context.explicit]);
            return null;
        }]})});
    try {
        for (const [at, action, text] of actions) {
            while (timer && timer.due <= at) {
                const next = timer;
                timer = undefined;
                now = next.due;
                next.run();
                await Promise.resolve();
            }
            now = at;
            if (action === 'start') {
                if (!startCompletion(view)) throw new Error('Start was not handled');
            } else if (action === 'close') {
                if (!closeCompletion(view)) throw new Error('Close was not handled');
            } else if (action === 'move') {
                view.dispatch({selection: {anchor: 0}});
            } else if (action === 'type') {
                const from = view.state.selection.main.head;
                view.dispatch({changes: {from, insert: text}, selection: {anchor: from + text.length},
                    userEvent: 'input.type'});
            }
            steps.push({deadline: timer?.due ?? null, status: completionStatus(view.state), calls: calls.slice()});
        }
        rows.push({name, typingDelay, actions, steps});
    } finally {
        view.destroy();
        globalThis.setTimeout = schedule;
        globalThis.clearTimeout = cancel;
    }
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
