// Capture with capture_browser_fixture.mjs and @codemirror/autocomplete.
import {EditorView} from '@codemirror/view';
import {autocompletion, completionStatus, currentCompletions, startCompletion} from '@codemirror/autocomplete';

async function until(test) {
    for (let i = 0; i < 200; i++) {
        if (test()) return;
        await new Promise(resolve => setTimeout(resolve, 5));
    }
    throw Error('Completion did not reach the expected state');
}

const rows = [];
const typingDelay = 117, updateSyncTime = 13;
for (const name of ['explicit_map', 'implicit_invalid', 'independent_sources']) {
    const implicit = name === 'implicit_invalid', multiple = name === 'independent_sources';
    const calls = [], typingDelays = [];
    let releaseStale, releaseFresh;
    const snapshot = (source, cx) => calls.push([source, cx.state.doc.toString(),
        new TextEncoder().encode(cx.state.sliceDoc(0, cx.pos)).length, cx.explicit]);
    const stale = cx => {
        snapshot('late', cx);
        return new Promise(resolve => {
            if (releaseStale) releaseFresh = resolve;
            else releaseStale = resolve;
        });
    };
    const primary = cx => {
        snapshot('primary', cx);
        return {from: 2, validFor: /^f$/, options: [{label: cx.pos === 3 ? 'fox' : 'follow'}]};
    };
    const view = new EditorView({
        doc: implicit ? 'é ' : 'é f', selection: {anchor: implicit ? 2 : 3}, parent: document.body,
        extensions: [autocompletion({activateOnTypingDelay: typingDelay, updateSyncTime,
            override: multiple ? [primary, stale] : [stale]})],
    });
    const read = () => [completionStatus(view.state), currentCompletions(view.state).map(o => o.label)];
    function type(text) {
        const pos = view.state.selection.main.head;
        view.dispatch({changes: {from: pos, insert: text}, selection: {anchor: pos + text.length}, userEvent: 'input.type'});
    }
    try {
        if (implicit) type('f');
        else startCompletion(view);
        await until(() => releaseStale && (!multiple || currentCompletions(view.state).length === 1));
        const initial = read();
        const schedule = globalThis.setTimeout;
        globalThis.setTimeout = function(callback, delay, ...args) {
            if (delay === typingDelay) typingDelays.push(delay);
            return schedule.call(this, callback, delay, ...args);
        };
        try {
            type('o');
        } finally {
            globalThis.setTimeout = schedule;
        }
        releaseStale({from: 2, options: [{label: 'foo'}], ...(implicit ? {validFor: /^f$/} : {map: () => null})});
        // The fulfilled source promise must start its retry before the next timer.
        await Promise.resolve();
        const afterReply = {calls: calls.slice(), status: read()};
        if (multiple) await until(() => calls.length === 4);
        releaseFresh({from: 2, options: [{label: 'foo'}]});
        await until(() => completionStatus(view.state) === 'active');
        rows.push({name, typingDelay, updateSyncTime, initial, typingDelays, afterReply, calls, final: read()});
    } finally {
        view.destroy();
    }
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
