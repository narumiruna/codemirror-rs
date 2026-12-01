// Capture with capture_browser_fixture.mjs and @codemirror/autocomplete.
import {EditorView} from '@codemirror/view';
import {autocompletion, completionStatus, currentCompletions, startCompletion} from '@codemirror/autocomplete';

const rows = [];
const typingDelay = 117, syncTime = 13, explicitDelay = 50;
const utf8 = new TextEncoder();

for (const name of ['result', 'empty-disabled', 'retry-disabled', 'explicit-disabled', 'retry-without-popup']) {
    const explicit = name === 'explicit-disabled';
    const noPopup = name === 'retry-without-popup';
    const calls = [], requests = {primary: [], late: []};
    const source = provider => context => {
        calls.push([provider, now, context.state.doc.toString(),
            utf8.encode(context.state.sliceDoc(0, context.pos)).length, context.explicit]);
        return new Promise(resolve => requests[provider].push(resolve));
    };

    // Use a manual clock for the autocomplete timers. Leave view and browser
    // timers alone. Capture when queries run, not just when they are scheduled.
    const timers = new Map();
    const schedule = globalThis.setTimeout, cancel = globalThis.clearTimeout;
    let now = 0, timerId = 1_000_000_000;
    globalThis.setTimeout = (callback, delay, ...args) => {
        if (delay !== typingDelay && delay !== syncTime && delay !== explicitDelay)
            return schedule(callback, delay, ...args);
        const id = timerId++;
        timers.set(id, {due: now + delay, delay, run: () => callback(...args)});
        return id;
    };
    globalThis.clearTimeout = id => {
        if (id >= 1_000_000_000) timers.delete(id);
        else cancel(id);
    };
    function advance(to) {
        if (to < now) throw Error('Completion clock moved backward');
        for (;;) {
            const next = Array.from(timers).sort(([, a], [, b]) => a.due - b.due)[0];
            if (!next || next[1].due > to) break;
            const [id, timer] = next;
            now = timer.due;
            timers.delete(id);
            timer.run();
        }
        now = to;
    }
    const view = new EditorView({doc: 'é ', selection: {anchor: 2}, parent: document.body,
        extensions: [autocompletion({activateOnTypingDelay: typingDelay, updateSyncTime: syncTime,
            override: [source('primary'), source('late')]})],
    });
    function type(text) {
        const from = view.state.selection.main.head;
        view.dispatch({changes: {from, insert: text}, selection: {anchor: from + text.length}, userEvent: 'input.type'});
    }
    function snapshot() {
        const deadlines = [...timers.values()].filter(timer => timer.delay !== syncTime).map(timer => timer.due);
        if (deadlines.length > 1) throw Error('More than one completion debounce');
        return {at: now, deadline: deadlines[0] ?? null, status: completionStatus(view.state),
            labels: currentCompletions(view.state).map(item => item.label), calls: calls.slice()};
    }
    const result = (label, validFor) => ({from: 2, options: [{label}], validFor});
    try {
        type('f');
        advance(typingDelay);
        requests.primary[0](noPopup ? null : result('fox', /^f$/));
        await Promise.resolve();
        advance(now + syncTime + 4);
        if (explicit) startCompletion(view);
        else type('o');
        const beforeReply = snapshot();
        advance(now + 7);
        requests.late[0](name === 'empty-disabled' ? null : result('fold', name === 'result' ? /^fo$/ : /^f$/));
        await Promise.resolve();
        const afterReply = snapshot();
        advance(beforeReply.deadline);
        const atOriginalDeadline = calls.slice();
        advance(afterReply.deadline);
        rows.push({name, typingDelay, syncTime, beforeReply, afterReply, atOriginalDeadline, finalCalls: calls});
    } finally {
        view.destroy();
        globalThis.setTimeout = schedule;
        globalThis.clearTimeout = cancel;
    }
}

globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
