// Capture with capture_browser_fixture.mjs and @codemirror/autocomplete.
import {EditorView} from '@codemirror/view';
import {autocompletion, completionStatus, currentCompletions, selectedCompletion, startCompletion} from '@codemirror/autocomplete';

const wait = ms => new Promise(resolve => setTimeout(resolve, ms));
async function until(predicate) {
    for (let i = 0; i < 100; i++) {
        if (predicate()) return;
        await wait(5);
    }
    throw Error('Completion did not reach the expected state');
}

const rows = [], typingDelay = 117, updateSyncTime = 13;
for (const name of ['retry_publication', 'scheduled_publication', 'both_empty']) {
    const scheduled = name === 'scheduled_publication', bothEmpty = name === 'both_empty';
    const calls = [], primary = [], late = [];
    let aborts = 0;
    const source = (name, requests) => cx => {
        calls.push([name, cx.state.doc.toString(), new TextEncoder().encode(cx.state.sliceDoc(0, cx.pos)).length, cx.explicit]);
        cx.addEventListener('abort', () => aborts++);
        return new Promise(resolve => requests.push(resolve));
    };
    const view = new EditorView({doc: '前 ', selection: {anchor: 2}, parent: document.body,
        extensions: [autocompletion({activateOnTypingDelay: typingDelay, updateSyncTime,
            override: [source('primary', primary), source('late', late)]})],
    });
    const result = label => ({from: 2, options: [{label}]});
    const read = () => [completionStatus(view.state), currentCompletions(view.state).map(o => o.label), selectedCompletion(view.state)?.label ?? null];
    const snapshot = () => ({calls: calls.slice(), state: read(), aborts});
    async function observe(action) {
        const schedule = globalThis.setTimeout, delays = [];
        globalThis.setTimeout = function(callback, delay, ...args) {
            if (delay === 50 || delay === typingDelay) delays.push(delay);
            return schedule.call(this, callback, delay, ...args);
        };
        try {
            action();
            await Promise.resolve();
            return {...snapshot(), delays};
        } finally {
            globalThis.setTimeout = schedule;
        }
    }
    try {
        view.dispatch({changes: {from: 2, insert: 'f'}, selection: {anchor: 3}, userEvent: 'input.type'});
        await until(() => primary[0] && late[0]);
        if (scheduled) {
            primary[0](result('fox'));
            await until(() => currentCompletions(view.state).length === 1);
        }
        const beforeRestart = snapshot();
        const {delays: restartDelays} = await observe(() => startCompletion(view));
        if (scheduled) await until(() => primary[1]);
        else await wait(typingDelay + 2);
        const afterRestart = {...snapshot(), delays: restartDelays};
        const row = {name, typingDelay, updateSyncTime, beforeRestart, afterRestart};
        if (scheduled) {
            row.afterPublish = await observe(() => {
                late[0](null);
                primary[1](result('follow'));
            });
        } else {
            const {delays} = await observe(() => primary[0](null));
            await wait(updateSyncTime + typingDelay + 2);
            row.afterEmpty = {...snapshot(), delays};
            row.afterSuperseded = await observe(() => late[0](bothEmpty ? null : result('fox')));
            if (!bothEmpty) row.afterPublish = await observe(() => late[1](result('follow')));
        }
        if (bothEmpty) {
            await wait(typingDelay + 2);
        } else {
            const dormant = scheduled ? late : primary;
            await until(() => dormant[1]);
            dormant[1](null);
            await until(() => completionStatus(view.state) === 'active');
        }
        row.final = snapshot();
        rows.push(row);
    } finally {
        view.destroy();
    }
}
globalThis.nativeSupport = rows.map(JSON.stringify);
