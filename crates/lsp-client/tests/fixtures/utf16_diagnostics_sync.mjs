// node utf16_diagnostics_sync.mjs <local npm archives>
// Run the real LSP plug-ins with a manual clock and an in-memory peer.
import assert from 'node:assert/strict';
import {appendFileSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const root = mkdtempSync(join(tmpdir(), 'lsp-utf16-diagnostics-sync-'));
const units = text => Array.from({length: text.length}, (_, index) => text.charCodeAt(index));
try {
    const {install, load, pins} = pinnedModules(process.argv[2], root, {offline: true});
    const name = '@codemirror/lsp-client';
    const {version, integrity} = pins.get(name);
    assert.equal(version, '6.3.1');
    appendFileSync(install(name).url, '\nexport {autoSync};\n');
    const {LSPClient, LSPPlugin, autoSync, serverDiagnostics} = await load(name);
    const {EditorState, Text} = await load('@codemirror/state');
    const client = new LSPClient({extensions: [serverDiagnostics()]});
    const wire = [];
    let receive;
    await client.connect({
        subscribe(fn) { receive = fn; },
        unsubscribe() { receive = undefined; },
        send(raw) {
            const message = JSON.parse(raw);
            if (message.method === 'initialize') queueMicrotask(() => receive(JSON.stringify({
                jsonrpc: '2.0', id: message.id, result: {capabilities: {textDocumentSync: 2}},
            })));
            else if (message.method?.startsWith('textDocument/')) wire.push(raw);
        },
    }).initializing;

    let now = 0, timerId = 0, syncs = 0;
    const timers = new Map(), scheduled = [];
    const {setTimeout, clearTimeout} = globalThis;
    globalThis.setTimeout = (run, delay) => {
        assert.equal(delay, 500);
        timers.set(++timerId, {due: now + delay, run});
        scheduled.push(delay);
        return timerId;
    };
    globalThis.clearTimeout = key => timers.delete(key);
    const sync = client.sync.bind(client);
    client.sync = () => { syncs++; sync(); };

    const docs = [['file:///a', ['A😀\ud800\r', 'tail']], ['file:///b', ['\udc00x']]];
    function open([uri, lines]) {
        const [spec] = client.plugin(uri, 'plaintext')[0];
        const view = {
            state: EditorState.create({doc: Text.of(lines), extensions: EditorState.lineSeparator.of('||')}),
            plugin(plugin) { return plugin === spec.value.plugin ? lsp : null; },
            dispatch(spec) {
                const tr = this.state.update(spec);
                this.state = tr.state;
                const update = {view, changes: tr.changes, docChanged: tr.docChanged};
                lsp.update(update);
                debounce.update(update);
            },
        };
        const lsp = new LSPPlugin(view, spec.value.arg);
        const debounce = autoSync.create(view);
        return {view, close() { debounce.destroy(); lsp.destroy(); }};
    }
    console.log(JSON.stringify({package: `${name}@${version}`, integrity,
        docs: docs.map(([uri, lines]) => [uri, lines.map(units)])}));
    const views = [];
    const steps = [
        ['open-two', 0, {open: [0, 1]}],
        ['split-pair-and-insert-a-stored-line', 10, {edit: [0, 2, 3, '\udc07||Q']}],
        ['selection-preserves-timer', 20, {select: 0}],
        ['other-file-timer', 50, {edit: [1, 1, 1, '\ud800']}],
        ['replace-first-timer', 100, {edit: [0, 0, 1, 'A']}],
        ['old-deadline-skips', 510],
        ['other-timer-flushes-both-files', 550],
        ['first-timer-still-fires', 600],
        ['manual-flush-keeps-timer', 650, {edit: [1, 2, 3, 'x'], manual: true}],
        ['equal-text-edit-timer-still-fires', 1150],
        ['pending-at-close', 1200, {edit: [0, 0, 0, '?']}],
        ['close-without-flush', 1210, {close: 0}],
        ['reopen-same-uri', 1220, {open: [0]}],
        ['closed-lifetime-timer-does-not-fire', 1700],
        ['reopened-edit-gets-a-new-timer', 1720, {edit: [0, 0, 0, '\udc00']}],
        ['reopened-timer-flushes-only-new-edit', 2220],
    ];
    try {
        for (const [step, time, action = {}] of steps) {
            now = time;
            for (const i of action.open ?? []) views[i] = open(docs[i]);
            if (action.edit) {
                const [i, from, to, insert] = action.edit;
                views[i].view.dispatch({changes: {from, to, insert}});
            }
            if (action.select != null) views[action.select].view.dispatch({selection: {anchor: 1}});
            if (action.close != null) views[action.close].close();
            if (action.manual) client.sync();
            for (const [id, timer] of timers) if (timer.due <= now) {
                timers.delete(id);
                timer.run();
            }
            await Promise.resolve();
            console.log(JSON.stringify({step, time, ...action,
                ...(action.edit ? {edit: [...action.edit.slice(0, 3), units(action.edit[3])]} : {}),
                scheduled: scheduled.splice(0), syncs, wire: wire.splice(0)}));
        }
        assert.equal(timers.size, 0);
        for (const view of views) view.close();
    } finally {
        Object.assign(globalThis, {setTimeout, clearTimeout});
        client.disconnect();
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
