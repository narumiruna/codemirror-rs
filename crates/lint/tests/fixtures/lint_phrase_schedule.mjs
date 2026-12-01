// Capture with capture_browser_fixture.mjs, @codemirror/lint, and the verified archives.
import {linter} from '@codemirror/lint';
import {Compartment, EditorState} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const delay = 1000;
const phrases = new Compartment();
const unrelated = new Compartment();
const translation = {'Diagnostics': 'Problems'};
const translated = EditorState.phrases.of(translation);
const sameText = EditorState.phrases.of({...translation});
const timers = new Map();
const steps = [];
let now = 0, starts = 0, refreshChecks = 0;
const {setTimeout: schedule, clearTimeout: cancel} = globalThis;
const realNow = Date.now;
Date.now = () => now;
globalThis.setTimeout = (callback, ms, ...args) => {
    if (ms !== delay) return schedule(callback, ms, ...args);
    const id = Symbol();
    timers.set(id, {due: now + ms, callback});
    return id;
};
globalThis.clearTimeout = id => {
    if (typeof id === 'symbol') timers.delete(id);
    else cancel(id);
};
let view;
try {
    view = new EditorView({doc: 'text', parent: document.body, extensions: [
        phrases.of([]), unrelated.of([]), linter(() => {
            starts++;
            return new Promise(() => {});
        }, {delay, needsRefresh: () => {
            refreshChecks++;
            return false;
        }}),
    ]});
    function step(label, time, effect) {
        now = time;
        if (effect) view.dispatch({effects: effect});
        for (const [id, {due, callback}] of timers) {
            if (due <= now) {
                timers.delete(id);
                callback();
            }
        }
        const waits = [...timers.values()].map(({due}) => due - now);
        steps.push([label, starts, refreshChecks, waits.join(',') || '-'].join('\t'));
    }
    step('initial', 0);
    step('unrelated configuration', 100, unrelated.reconfigure(EditorState.tabSize.of(2)));
    step('install translation', 500, phrases.reconfigure(translated));
    step('old wake canceled', 1000);
    step('new wake starts source', 1500);
    step('same map', 1600, phrases.reconfigure(EditorState.phrases.of(translation)));
    step('distinct map with the same text', 1700, phrases.reconfigure(sameText));
    step('remove translation', 2000, phrases.reconfigure([]));
    step('removed map wake canceled', 2700);
    step('new wake starts source again', 3000);
} finally {
    view?.destroy();
    Date.now = realNow;
    globalThis.setTimeout = schedule;
    globalThis.clearTimeout = cancel;
}
globalThis.nativeSupport = steps;
