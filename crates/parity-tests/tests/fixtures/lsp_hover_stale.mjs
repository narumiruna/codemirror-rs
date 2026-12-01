// Replay with capture_browser_fixture.mjs and the pinned @codemirror/lsp-client.
// A local in-memory peer returns plain text only. No server is started.
import {activateHover, EditorView} from '@codemirror/view';
import {hoverTooltips, LSPClient} from '@codemirror/lsp-client';

const uri = 'file:///source.rs', otherUri = 'file:///other.rs';
const doc = 'head\n😀alpha', otherDoc = 'other';
const pos = 9;
const capabilities = {hoverProvider: true, textDocumentSync: 2};
const result = {
    contents: {kind: 'plaintext', value: 'hover reply'},
    range: {start: {line: 1, character: 2}, end: {line: 1, character: 7}},
};
const bytes = text => new TextEncoder().encode(text).length;
const tick = () => new Promise(resolve => setTimeout(resolve, 0));
const traces = [{package: '@codemirror/lsp-client@6.3.1',
    integrity: 'sha512-8uCLbozDGJKxEHKkPy3np4dNOvN1sLkRogsFkqm9QSK5nWwPktiqIeh+c9PWD1P3PUwnCgwfS1YWWNuuyts/dw==',
    uri, otherUri, doc, otherDoc, offset: bytes(doc.slice(0, pos)), capabilities, result}];

const insert = {uri, from: 0, to: 0, insert: '🦊'};
const remove = {uri, from: 0, to: 2, insert: ''};
for (const [name, steps] of [
    ['unchanged', []],
    ['other-document', [{...insert, uri: otherUri}]],
    ['source-edit', [insert]],
    ['cancel-out-before-sync', [insert, remove]],
    ['cancel-out-across-sync', [insert, {sync: true}, remove]],
]) {
    let receive;
    const wire = [];
    const {promise: requested, resolve: sawRequest} = Promise.withResolvers();
    const client = new LSPClient();
    const reply = (id, result) => receive(JSON.stringify({jsonrpc: '2.0', id, result}));
    await client.connect({subscribe(fn) { receive = fn; }, unsubscribe() {}, send(raw) {
        const message = JSON.parse(raw);
        if (message.method === 'initialize') queueMicrotask(() => reply(message.id, {capabilities}));
        else wire.push(message);
        if (message.method === 'textDocument/hover') sawRequest(message);
    }}).initializing;

    const source = new EditorView({doc, extensions: [client.plugin(uri, 'rust'), hoverTooltips()],
        parent: document.body});
    const other = new EditorView({doc: otherDoc, extensions: [client.plugin(otherUri, 'rust')],
        parent: document.body});
    // Wait for the request itself, not a timer that can let layout invalidate it.
    activateHover(source, pos, 1);
    const request = await requested;
    const edits = [];
    for (const step of steps) {
        if (step.sync) {
            client.sync();
            edits.push(step);
        } else {
            const view = step.uri === uri ? source : other;
            edits.push({...step, from: bytes(view.state.sliceDoc(0, step.from)),
                to: bytes(view.state.sliceDoc(0, step.to))});
            view.dispatch({changes: {from: step.from, to: step.to, insert: step.insert}});
        }
    }
    client.sync();
    reply(request.id, result);
    await tick();
    const hover = source.dom.querySelector('.cm-lsp-hover-tooltip')?.textContent ?? null;
    const synced = wire.filter(message => message.method === 'textDocument/didChange')
        .map(message => message.params);
    traces.push({name, params: request.params, edits, synced, hover});
    source.destroy();
    other.destroy();
    await tick();
    client.disconnect();
}
globalThis.nativeSupport = traces.map(value => JSON.stringify(value));
