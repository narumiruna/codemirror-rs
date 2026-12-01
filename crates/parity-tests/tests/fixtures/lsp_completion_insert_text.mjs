// Capture stock completion acceptance with capture_browser_fixture.mjs.
// The peer only answers initialize and completion, in memory.
import {acceptCompletion, autocompletion, completionStatus, startCompletion} from '@codemirror/autocomplete';
import {EditorView} from '@codemirror/view';
import {LSPClient, serverCompletionSource} from '@codemirror/lsp-client';

const uri = 'file:///fixture.txt';
const doc = '😀 pr';
const caret = doc.length;
const range = {start: {line: 0, character: 3}, end: {line: 0, character: caret}};
const cases = [
    ['empty-insert-text', {label: 'print', filterText: 'printer', insertText: ''}],
    ['omitted-insert-text', {label: 'print', filterText: 'printer'}],
    ['nonempty-insert-text', {label: 'print', insertText: 'print()'}],
    ['whitespace-insert-text', {label: 'print', insertText: ' '}],
    ['explicit-edit', {label: 'print', insertText: '', textEdit: {range, newText: 'println()'}}],
];
const client = new LSPClient();
let receive, resolveRequest;
const reply = (id, result) => receive(JSON.stringify({jsonrpc: '2.0', id, result}));
await client.connect({
    subscribe(callback) { receive = callback; },
    unsubscribe() { receive = undefined; },
    send(raw) {
        const message = JSON.parse(raw);
        if (message.method === 'initialize') {
            queueMicrotask(() => reply(message.id, {capabilities: {completionProvider: {}}}));
        } else if (message.method === 'textDocument/completion') {
            resolveRequest(message);
        }
    },
}).initializing;

const trace = [{
    package: '@codemirror/lsp-client@6.3.1',
    integrity: 'sha512-8uCLbozDGJKxEHKkPy3np4dNOvN1sLkRogsFkqm9QSK5nWwPktiqIeh+c9PWD1P3PUwnCgwfS1YWWNuuyts/dw==',
    uri, doc, caret: new TextEncoder().encode(doc).length,
}];
for (const [name, item] of cases) {
    const request = Promise.withResolvers();
    resolveRequest = request.resolve;
    const view = new EditorView({
        doc, selection: {anchor: caret}, parent: document.body,
        extensions: [client.plugin(uri, 'plaintext'), autocompletion({
            override: [serverCompletionSource], interactionDelay: 0,
        })],
    });
    try {
        if (!startCompletion(view)) throw Error(`cannot start completion: ${name}`);
        const {id, method, params} = await request.promise;
        const result = [item];
        reply(id, result);
        const deadline = AbortSignal.timeout(1000);
        while (completionStatus(view.state) === 'pending') {
            deadline.throwIfAborted();
            await new Promise(resolve => setTimeout(resolve, 10));
        }
        if (!acceptCompletion(view)) throw Error(`cannot accept completion: ${name}`);
        trace.push({name, method, params, result, accepted: view.state.doc.toString()});
    } finally {
        view.destroy();
    }
}
client.disconnect();

globalThis.nativeSupport = trace.map(row => JSON.stringify(row));
