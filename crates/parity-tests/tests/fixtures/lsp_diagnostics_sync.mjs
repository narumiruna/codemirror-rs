// Capture with capture_browser_fixture.mjs and the SHA-512-pinned packages.
// Only an in-memory LSP peer and a manual clock are used.
import {StateEffect} from '@codemirror/state';
import {EditorView} from '@codemirror/view';
import {LSPClient, serverDiagnostics} from '@codemirror/lsp-client';

const uri = 'file:///main.rs', otherUri = 'file:///other.rs';
const doc = 'old', otherDoc = '🦊';
const capabilities = {textDocumentSync: 2};
const wire = [];
let receive;
const client = new LSPClient({extensions: [serverDiagnostics()]});
await client.connect({subscribe(fn) { receive = fn; }, unsubscribe() {}, send(raw) {
    const message = JSON.parse(raw);
    if (message.method === 'initialize') queueMicrotask(() => receive(JSON.stringify({
        jsonrpc: '2.0', id: message.id, result: {capabilities}
    })));
    else if (message.method.startsWith('textDocument/')) wire.push(message);
}}).initializing;

const firstTimer = 1_000_000_000;
let now = 0, id = firstTimer, syncs = 0;
const scheduled = [], timers = new Map();
const setTimeout = globalThis.setTimeout, clearTimeout = globalThis.clearTimeout;
globalThis.setTimeout = (callback, delay, ...args) => {
    if (delay !== 500) return setTimeout(callback, delay, ...args);
    scheduled.push(delay);
    const timer = id++;
    timers.set(timer, {due: now + delay, run: () => callback(...args)});
    return timer;
};
globalThis.clearTimeout = timer => {
    if (timer >= firstTimer) timers.delete(timer);
    else clearTimeout(timer);
};
const sync = client.sync.bind(client);
client.sync = () => { syncs++; sync(); };
const make = (doc, uri) => new EditorView({doc, extensions: client.plugin(uri, 'rust')});
const views = [make(doc, uri), make(otherDoc, otherUri)];
const trace = [{package: '@codemirror/lsp-client@6.3.1',
    integrity: 'sha512-8uCLbozDGJKxEHKkPy3np4dNOvN1sLkRogsFkqm9QSK5nWwPktiqIeh+c9PWD1P3PUwnCgwfS1YWWNuuyts/dw==',
    capabilities, docs: [[uri, doc], [otherUri, otherDoc]]}];

async function step(name, time, action = {}) {
    now = time;
    const {edit, select, detach, drop, manualSync} = action;
    if (edit) views[edit[0]].dispatch({changes: {from: 0, insert: edit[1]}});
    if (select != null) views[select].dispatch({selection: {anchor: 1}});
    if (detach != null) views[detach].dispatch({effects: StateEffect.reconfigure.of([])});
    if (drop != null) views[drop].destroy();
    if (manualSync) client.sync();
    for (const [key, timer] of timers) if (timer.due <= now) {
        timers.delete(key);
        timer.run();
    }
    await Promise.resolve();
    trace.push({name, time, ...action, scheduled: scheduled.splice(0), syncs, messages: wire.splice(0)});
}
try {
    await step('open-two', 0);
    await step('schedule-first', 10, {edit: [0, 'A']});
    await step('ignore-selection-only', 25, {select: 0});
    await step('schedule-other', 50, {edit: [1, 'B']});
    await step('replace-first-timer', 100, {edit: [0, 'é']});
    await step('superseded-timer-does-not-fire', 510);
    await step('other-view-timer-syncs-all-documents', 550);
    await step('first-view-timer-still-fires', 600);
    await step('manual-sync-does-not-cancel-timer', 650, {edit: [0, '!'], manualSync: true});
    await step('timer-after-manual-sync', 1150);
    await step('pending-at-detach', 1200, {edit: [0, '?']});
    await step('detach', 1210, {detach: 0});
    await step('pending-at-drop', 1250, {edit: [1, '?']});
    await step('drop', 1260, {drop: 1});
    await step('neither-removed-timer-fires', 1800);
    views[0].destroy();
    if (timers.size) throw Error('unexpected timers left');
} finally {
    globalThis.setTimeout = setTimeout;
    globalThis.clearTimeout = clearTimeout;
    client.disconnect();
}
globalThis.nativeSupport = trace.map(value => JSON.stringify(value));
