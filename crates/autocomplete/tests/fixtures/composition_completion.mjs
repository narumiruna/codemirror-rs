// Capture with capture_browser_fixture.mjs and @codemirror/autocomplete.
import {autocompletion, closeCompletion, completionStatus, currentCompletions, startCompletion} from '@codemirror/autocomplete';
import {EditorView} from '@codemirror/view';

// Use a controlled clock to check both delay boundaries without measuring browser latency.
function clock() {
    const {setTimeout, clearTimeout} = globalThis;
    const dateNow = Date.now;
    const queue = new Map();
    let now = 0, nextId = 0;
    globalThis.setTimeout = (run, delay) => {
        const id = ++nextId;
        queue.set(id, {run, due: now + delay});
        return id;
    };
    globalThis.clearTimeout = id => queue.delete(id);
    Date.now = () => 10000 + now;
    return {
        advance(stop) {
            for (;;) {
                const next = Array.from(queue).filter(([, timer]) => timer.due <= stop)
                    .sort((a, b) => a[1].due - b[1].due)[0];
                if (!next) break;
                const [id, {due, run}] = next;
                queue.delete(id);
                now = due;
                run();
            }
            now = stop;
        },
        restore() {
            Object.assign(globalThis, {setTimeout, clearTimeout});
            Date.now = dateNow;
        },
    };
}

const cases = [
    ['moved', true, '0:start 0:type 10:tick 12:move 13:end 32:tick 33:tick 82:tick 83:tick 84:reply0 84:reply1'],
    ['typing_only', true, '0:start 0:type 1:end 9:tick 10:tick 11:reply0 80:tick'],
    ['move_then_type', true, '0:start 1:move 2:type 3:end 11:tick 12:tick 13:reply0 80:tick'],
    ['type_move_type', true, '0:start 0:type 1:move 2:type 3:end 12:tick 13:reply0 80:tick'],
    ['no_typing_activation', false, '0:start 0:type 1:move 2:end 21:tick 22:tick 71:tick 72:tick 73:reply0'],
    ['explicit_running', false, '0:start 1:type 2:move 3:explicit 53:tick 60:end 79:tick 80:tick 81:reply0 82:reply1'],
    ['dismiss_before_restart', false, '0:start 0:type 1:move 2:end 3:explicit 4:close 22:tick 71:tick 72:tick 73:reply0'],
    ['overlapping_restarts', false, '0:start 0:type 1:move 2:end 3:start 4:type 5:move 6:end 21:tick 22:tick 25:tick 26:tick 72:tick 75:tick 76:tick 77:reply0'],
    ['move_only', true, '0:start 1:move 2:end 80:tick'],
    ['reset_tracking', true, '0:start 0:type 1:move 2:start 3:end 80:tick'],
];
const rows = [];
const encoder = new TextEncoder();
for (const [name, activate, steps] of cases) {
    const calls = [], replies = [];
    let aborts = 0;
    const view = new EditorView({doc: '😀 fa', selection: {anchor: 5}, parent: document.body,
        extensions: [autocompletion({activateOnTyping: activate, activateOnTypingDelay: 10,
            override: [context => {
                const pos = encoder.encode(context.state.doc.sliceString(0, context.pos)).length;
                calls.push(`${pos}:${Number(context.explicit)}`);
                context.addEventListener('abort', () => aborts++);
                return new Promise(resolve => replies.push(resolve));
            }],
        })],
    });
    const timer = clock();
    try {
        for (const step of steps.split(' ')) {
            const [ms, action] = step.split(':');
            timer.advance(Number(ms));
            if (action === 'start' || action === 'end') {
                view.contentDOM.dispatchEvent(new CompositionEvent(`composition${action}`, {bubbles: true}));
            } else if (action === 'type') {
                const {from, to} = view.state.selection.main;
                view.dispatch({changes: {from, to, insert: 'x'}, selection: {anchor: from + 1}, userEvent: 'input.type.compose'});
            } else if (action === 'move') {
                view.dispatch({selection: {anchor: 4}});
            } else if (action === 'explicit') {
                if (!startCompletion(view)) throw new Error('Explicit completion did not start');
            } else if (action === 'close') {
                if (!closeCompletion(view)) throw new Error('Could not dismiss pending completion');
            } else if (action.startsWith('reply')) {
                const index = Number(action.slice(5));
                replies[index]({from: 3, filter: false, options: [{label: `option${index}`}]});
                await Promise.resolve();
            } else if (action !== 'tick') {
                throw new Error(`Unknown action ${action}`);
            }
            rows.push([name, Number(activate), ms, action, completionStatus(view.state) ?? '-',
                calls.join(',') || '-', aborts,
                currentCompletions(view.state).map(option => option.label).join(',') || '-',
            ].join('\t'));
        }
    } finally {
        view.destroy();
        timer.restore();
    }
}
globalThis.nativeSupport = rows;
