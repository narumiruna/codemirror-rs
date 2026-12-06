// node crates/lsp-client/tests/fixtures/utf16_notification_routing.mjs <local-archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'supply the local archives');
const scratch = mkdtempSync(join(tmpdir(), 'lsp-utf16-notification-routing-'));
try {
    const {load, pins} = pinnedModules(process.argv[2], scratch, {offline: true});
    const name = '@codemirror/lsp-client';
    const {version, integrity} = pins.get(name);
    assert.equal(version, '6.3.1');
    const {LSPClient, LSPPlugin, serverDiagnostics} = await load(name);
    const {EditorState} = await load('@codemirror/state');
    const {setDiagnosticsEffect} = await load('@codemirror/lint');
    const uri = 'file:///memory/notification.rs';
    const log = 'window/logMessage', show = 'window/showMessage';
    const diagnostics = 'textDocument/publishDiagnostics', custom = 'example/notice';
    const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
    const trace = [];
    const record = (seenClient, who, method, params) => {
        assert.equal(seenClient, client);
        trace.push([who, method, JSON.stringify(params) ?? null]);
    };
    const handlers = (who, methods) => ({notificationHandlers: Object.fromEntries(
        methods.map(method => [method, (seenClient, params) => {
            record(seenClient, who, method, params);
            return params?.claim === who;
        }]))});
    const client = new LSPClient({
        ...handlers('client', [log, show, custom]),
        extensions: [handlers('first', [log, diagnostics, custom]), serverDiagnostics(),
            handlers('last', [log, diagnostics, custom])],
        unhandledNotification: (seenClient, method, params) => record(seenClient, 'unhandled', method, params),
    });
    let receive, plugin;
    const sent = [];
    const deliver = message => receive(JSON.stringify({jsonrpc: '2.0', ...message}));
    const step = (step, message) => {
        const wire = JSON.stringify({jsonrpc: '2.0', ...message});
        receive(wire);
        console.log(JSON.stringify({step, wire, trace: trace.splice(0)}));
    };
    const error = console.error, warn = console.warn;
    try {
        await client.connect({
            subscribe(fn) { receive = fn; },
            unsubscribe(fn) { assert.equal(fn, receive); },
            send(raw) {
                const message = JSON.parse(raw);
                if (message.method === 'initialize') {
                    queueMicrotask(() => deliver({id: message.id, result: {capabilities: {textDocumentSync: 2}}}));
                } else {
                    sent.push(message);
                }
            },
        }).initializing;
        console.error = text => trace.push(['error', units(text)]);
        console.warn = text => trace.push(['warning', units(text)]);
        console.log(JSON.stringify({pin: [name, version, integrity], uri}));
        const message = '\ud800😀\0\udc00\r\n<&';
        step('show consumes without a view', {method: show, params: {type: 1, message}});
        const initial = 'A😀\ud800Z', insert = '\udc00!';
        const [spec] = client.plugin(uri, 'rust')[0];
        const view = {
            state: EditorState.create({doc: initial}),
            plugin(type) { return type === spec.value.plugin ? plugin : null; },
            dispatch(spec) {
                const tr = this.state.update(spec);
                this.state = tr.state;
                plugin.update(tr);
                const effect = tr.effects.find(e => e.is(setDiagnosticsEffect));
                if (effect) {
                    trace.push(['diagnostics', uri, client.workspace.getFile(uri).version,
                        effect.value.map(d => [d.from, d.to, d.severity, units(d.message)])]);
                }
            },
        };
        plugin = new LSPPlugin(view, spec.value.arg);
        view.dispatch({changes: {from: 2, insert}});
        console.log(JSON.stringify({open: units(initial), edit: {from: 2, insert: units(insert)}}));
        for (const claim of ['client', 'first', 'last', null]) {
            step(`log: ${claim ?? 'stock'} claims`, {method: log, params: {type: 2, message, claim}});
        }
        step('stock error', {method: log, params: {type: 1, message}});
        step('stock log consumes without action', {method: log, params: {type: 4, message}});
        step('stock show consumes without action', {method: show, params: {type: 4, message}});
        step('custom array', {method: custom, params: [message, {nested: '\udc00'}]});
        step('custom without params', {method: custom});
        step('unknown method', {method: 'example/unknown', params: {message}});
        const item = {range: {start: {line: 0, character: 2}, end: {line: 0, character: 3}},
            message, severity: 3};
        step('early extension claims diagnostics', {method: diagnostics,
            params: {uri, version: 0, diagnostics: [item], claim: 'first'}});
        step('diagnostics claims and maps through pending edits', {method: diagnostics,
            params: {uri, version: 0, diagnostics: [item]}});
        step('diagnostics claims an empty batch', {method: diagnostics,
            params: {uri, diagnostics: []}});
        step('stale diagnostics falls through to later extension', {method: diagnostics,
            params: {uri, version: 1, diagnostics: [item], claim: 'last'}});
        step('unknown diagnostics falls through to unhandled', {method: diagnostics,
            params: {uri: 'file:///memory/unknown', version: 0, diagnostics: [item]}});
        step('a peer request is not a notification', {id: 42, method: log, params: {type: 2, message}});
        assert.equal(sent.at(-1).id, 42);
        assert.equal(sent.at(-1).error.code, -32601);
    } finally {
        console.error = error;
        console.warn = warn;
        plugin?.destroy();
        client.disconnect();
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
