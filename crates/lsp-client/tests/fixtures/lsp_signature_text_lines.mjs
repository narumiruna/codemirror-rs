// Capture with capture_browser_fixture.mjs <archives> <headless-chrome> @codemirror/lsp-client <this-file>.
import {LSPClient, showSignatureHelp, signatureHelp} from '@codemirror/lsp-client';
import {Text} from '@codemirror/state';
import {EditorView, showTooltip} from '@codemirror/view';

const uri = 'file:///memory/signature.txt';
const lines = ['prefix 🦀\r', 'a\r\nf(', 'x)'];
const capabilities = {signatureHelpProvider: {}, textDocumentSync: {openClose: true, change: 2}};
const result = {signatures: [{label: 'f(x)', parameters: [{label: 'x'}]}]};
const rows = [];
for (const [name, doc, caret] of [
    ['stored-line-end', Text.of(lines), lines[0].length],
    ['same-line-crlf', Text.of(lines), lines[0].length + 1 + lines[1].length],
    ['normalized-string', lines.join('\n'), 'prefix 🦀\na\nf('.length],
]) {
    const ready = Promise.withResolvers();
    const client = new LSPClient();
    let receive, open, request;
    const reply = (id, result) => receive(JSON.stringify({jsonrpc: '2.0', id, result}));
    await client.connect({
        subscribe(fn) { receive = fn; }, unsubscribe() {}, send(raw) {
            const message = JSON.parse(raw);
            if (message.method === 'initialize') queueMicrotask(() => reply(message.id, {capabilities}));
            if (message.method === 'textDocument/didOpen') open = message;
            if (message.method === 'textDocument/signatureHelp') {
                request = message;
                queueMicrotask(() => reply(message.id, result));
            }
        },
    }).initializing;
    const view = new EditorView({doc, selection: {anchor: caret}, parent: document.body,
        extensions: [client.plugin(uri, 'plaintext'), signatureHelp({keymap: false}),
            EditorView.updateListener.of(({state}) => {
                if (state.facet(showTooltip).length) ready.resolve();
            })],
    });
    try {
        if (!showSignatureHelp(view)) throw Error('signature command declined');
        await ready.promise;
        const byte = pos => new TextEncoder().encode(view.state.doc.sliceString(0, pos)).length;
        const tooltip = view.state.facet(showTooltip)[0];
        rows.push({name, open, lines: name === 'normalized-string' ? null : lines,
            caret: byte(caret), method: request.method, params: request.params, result, anchor: byte(tooltip.pos)});
    } finally {
        view.destroy();
        client.disconnect();
    }
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
