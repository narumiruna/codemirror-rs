// node crates/parity-tests/tests/fixtures/lsp_notification_handlers.mjs <archive-root>
// The peer exchanges JSON only in memory. A headless view records diagnostics.
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = realpathSync(mkdtempSync(join(tmpdir(), 'lsp-notification-handlers-')));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), root);
    const {LSPClient, LSPPlugin, serverDiagnostics} = await load('@codemirror/lsp-client');
    const {EditorState} = await load('@codemirror/state');
    const pin = pins.get('@codemirror/lsp-client');
    const uri = 'file:///notification.rs';
    const log = 'window/logMessage', diagnostics = 'textDocument/publishDiagnostics';
    const custom = 'example/notice';
    const trace = [];
    let receive, client;
    const handler = (name, method) => (seenClient, params) => {
        assert.equal(seenClient, client);
        trace.push([name, method, params ?? null]);
        return method === log && name === params.claim;
    };
    const handlers = (name, methods) => ({notificationHandlers: Object.fromEntries(
        methods.map(method => [method, handler(name, method)]))});
    client = new LSPClient({
        ...handlers('client', [log, custom]),
        extensions: [handlers('first', [log, diagnostics, custom]), serverDiagnostics(),
            handlers('last', [log, diagnostics])],
        unhandledNotification(seenClient, method, params) {
            assert.equal(seenClient, client);
            trace.push(['unhandled', method, params ?? null]);
        },
    });
    const wire = [];
    const deliver = message => receive(JSON.stringify({jsonrpc: '2.0', ...message}));
    await client.connect({
        subscribe(callback) { receive = callback; },
        unsubscribe(callback) { assert.equal(callback, receive); },
        send(raw) {
            const message = JSON.parse(raw);
            if (message.method === 'initialize') {
                queueMicrotask(() => deliver({id: message.id, result: {capabilities: {}}}));
            } else {
                wire.push(message);
            }
        },
    }).initializing;
    const doc = 'name';
    const view = {
        state: EditorState.create({doc}), plugin: () => plugin,
        dispatch(spec) {
            this.state = this.state.update(spec).state;
            trace.push(['diagnostics']);
        },
    };
    const plugin = new LSPPlugin(view, {client, uri, languageID: 'rust'});
    const logStep = (name, claim, type = 2) => [name, {method: log, params: {type, message: name, claim}}];
    const diagnosticStep = (name, version, file = uri) => [name, {method: diagnostics,
        params: {uri: file, version, diagnostics: []}}];
    const warn = console.warn;
    try {
        console.warn = text => trace.push(['warning', text]);
        console.log(JSON.stringify({package: `${pin.name}@${pin.version}`, integrity: pin.integrity, uri, doc}));
        for (const [name, message] of [
            logStep('client-claims', 'client'),
            logStep('first-extension-claims', 'first'),
            logStep('last-extension-claims', 'last'),
            logStep('stock-window-handler', null),
            logStep('stock-window-handler-consumes-noop', null, 4),
            ['unknown-notification', {method: 'example/unknown', params: [1, 2]}],
            ['declined-notification-without-params', {method: custom}],
            diagnosticStep('diagnostics-claims-before-last-extension', 0),
            diagnosticStep('stale-diagnostics-declines', 1),
            diagnosticStep('unknown-document-diagnostics-declines', 0, 'file:///unknown.rs'),
            ['request-does-not-use-notification-handlers', {id: 42, method: log, params: {type: 2, message: 'request'}}],
        ]) {
            deliver(message);
            console.log(JSON.stringify({name, message, trace: trace.splice(0)}));
        }
        assert.equal(wire.at(-1).id, 42);
        assert.equal(wire.at(-1).error.code, -32601);
    } finally {
        console.warn = warn;
        plugin.destroy();
        client.disconnect();
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
