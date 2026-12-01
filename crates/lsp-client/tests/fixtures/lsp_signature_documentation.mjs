// Capture with capture_browser_fixture.mjs. The fake peer only sends in-memory replies.
import {LSPClient, nextSignature, showSignatureHelp, signatureHelp} from '@codemirror/lsp-client';
import {EditorView, showTooltip} from '@codemirror/view';

const uri = 'file:///signature.txt';
const doc = '😀f(x)';
const caret = doc.indexOf('(') + 1;
const cases = [
    ['omitted', {label: 'f(x)'}],
    ['nonempty', {label: 'f(x, y)', documentation: 'Two values'}],
    ['whitespace', {label: 'f(a)', documentation: ' '}],
    ['structured-empty', {label: 'f(b)', documentation: {kind: 'plaintext', value: ''}}],
    ['empty-string', {label: 'f(c)', documentation: ''}],
];
const result = {signatures: cases.map(([, signature]) => signature)};
const {promise: tooltipReady, resolve: resolveTooltipReady} = Promise.withResolvers();
const client = new LSPClient();
let receive, request;
const reply = (id, result) => receive(JSON.stringify({jsonrpc: '2.0', id, result}));
await client.connect({
    subscribe(callback) { receive = callback; },
    unsubscribe() { receive = undefined; },
    send(raw) {
        const message = JSON.parse(raw);
        if (message.method === 'initialize') {
            queueMicrotask(() => reply(message.id, {capabilities: {signatureHelpProvider: {}}}));
        } else if (message.method === 'textDocument/signatureHelp') {
            request = message;
            queueMicrotask(() => reply(message.id, result));
        }
    },
}).initializing;

const view = new EditorView({doc, selection: {anchor: caret}, parent: document.body,
    extensions: [client.plugin(uri, 'plaintext'), signatureHelp({keymap: false}),
        EditorView.updateListener.of(({state}) => {
            if (state.facet(showTooltip).length) resolveTooltipReady();
        })],
});
try {
    if (!showSignatureHelp(view)) throw new Error('signature command declined');
    await tooltipReady;
    const rows = [{
        package: '@codemirror/lsp-client@6.3.1',
        integrity: 'sha512-8uCLbozDGJKxEHKkPy3np4dNOvN1sLkRogsFkqm9QSK5nWwPktiqIeh+c9PWD1P3PUwnCgwfS1YWWNuuyts/dw==',
        uri, doc, caret: new TextEncoder().encode(doc.slice(0, caret)).length,
        method: request.method, params: request.params, result,
    }];
    for (const [index, [name]] of cases.entries()) {
        if (index && !nextSignature(view)) throw new Error(`cannot select overload: ${name}`);
        const tooltip = view.state.facet(showTooltip)[0].create(view).dom;
        rows.push({name, label: tooltip.querySelector('.cm-lsp-signature').textContent,
            documentation: tooltip.querySelector('.cm-lsp-signature-documentation')?.textContent ?? null});
    }
    globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
} finally {
    view.destroy();
    client.disconnect();
}
