// Replay with capture_browser_fixture.mjs. The LSP transport is in memory.
import {activateHover, closeHoverTooltips, EditorView} from '@codemirror/view';
import {hoverTooltips, LSPClient} from '@codemirror/lsp-client';

const uri = 'file:///source.rs', doc = 'head\n😀alpha beta', pos = 9;
const capabilities = {hoverProvider: true, textDocumentSync: 2};
const encoder = new TextEncoder();
const byteOffset = offset => encoder.encode(doc.slice(0, offset)).length;
const metadata = {package: '@codemirror/lsp-client@6.3.1',
    integrity: 'sha512-8uCLbozDGJKxEHKkPy3np4dNOvN1sLkRogsFkqm9QSK5nWwPktiqIeh+c9PWD1P3PUwnCgwfS1YWWNuuyts/dw==',
    uri, doc, offset: byteOffset(pos), capabilities};
const trace = [metadata];
const contents = {kind: 'plaintext', value: 'hover reply'};
const client = new LSPClient();
let receive, resolveRequest;
const reply = (id, result) => receive(JSON.stringify({jsonrpc: '2.0', id, result}));
await client.connect({
    subscribe(handler) { receive = handler; },
    unsubscribe() { receive = undefined; },
    send(raw) {
        const message = JSON.parse(raw);
        if (message.method === 'initialize') queueMicrotask(() => reply(message.id, {capabilities}));
        if (message.method === 'textDocument/hover') resolveRequest(message);
    },
}).initializing;
const tooltip = hoverTooltips();
const view = new EditorView({doc, extensions: [client.plugin(uri, 'rust'), tooltip], parent: document.body});
try {
    for (const [name, result] of [
        ['omitted-range', {contents}],
        ['explicit-range', {contents, range: {start: {line: 1, character: 2}, end: {line: 1, character: 7}}}],
        ['null-result', null],
        ['null-range', {contents, range: null}],
    ]) {
        const {promise, resolve} = Promise.withResolvers();
        resolveRequest = resolve;
        activateHover(view, pos, 1, {tooltip});
        const request = await promise;
        reply(request.id, result);
        // Allow the hover manager to apply the result, including a null reply.
        await new Promise(resolve => setTimeout(resolve, 0));
        const [hover] = view.state.field(tooltip.active);
        const actual = hover ? {
            from: byteOffset(hover.pos), to: byteOffset(hover.end), above: hover.above,
            text: view.dom.querySelector('.cm-lsp-hover-tooltip').textContent,
        } : null;
        trace.push({name, params: request.params, result, hover: actual});
        view.dispatch({effects: closeHoverTooltips});
    }
} finally {
    view.destroy();
    await Promise.resolve();
    client.disconnect();
}
globalThis.nativeSupport = trace.map(row => JSON.stringify(row));
