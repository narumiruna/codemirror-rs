// Replay with capture_browser_fixture.mjs, the SHA-512-pinned lsp-client package,
// and a trusted headless browser. The peer and all documents are in memory.
import {EditorView, keymap} from '@codemirror/view';
import {LSPClient, jumpToDeclaration, jumpToDefinition, jumpToDefinitionKeymap,
    jumpToImplementation, jumpToTypeDefinition} from '@codemirror/lsp-client';

const assert = (condition, message) => { if (!condition) throw Error(message); };
const tick = () => new Promise(resolve => setTimeout(resolve, 0));
const uri = 'file:///workspace/src/main.rs', otherUri = 'file:///workspace/lib/é.rs';
const doc = 'head\n😀alpha = alpha\ntail', otherDoc = 'é\n  alpha';
const loc = (uri, line, from, to) => ({uri, range: {start: {line, character: from}, end: {line, character: to}}});
const same = loc(uri, 1, 10, 15), other = loc(otherUri, 1, 2, 7);
const unknown = loc('https://example.invalid/not-open', 0, 0, 1);
const commands = {definition: jumpToDefinition, declaration: jumpToDeclaration,
    typeDefinition: jumpToTypeDefinition, implementation: jumpToImplementation};
const capabilities = {textDocumentSync: 2, definitionProvider: true, declarationProvider: {},
    typeDefinitionProvider: true, implementationProvider: true};
const bytePos = (state, pos) => new TextEncoder().encode(state.sliceDoc(0, pos)).length;
const make = (doc, extensions = []) => new EditorView({doc, extensions, parent: document.body});

async function peer(capabilities) {
    let receive;
    const wire = [];
    const client = new LSPClient();
    const reply = (id, result) => receive(JSON.stringify({jsonrpc: '2.0', id, result}));
    await client.connect({subscribe(fn) { receive = fn; }, unsubscribe() {}, send(raw) {
        const message = JSON.parse(raw);
        if (message.method === 'initialize') queueMicrotask(() => reply(message.id, {capabilities}));
        else wire.push(message);
    }}).initializing;
    return {client, reply, wire};
}

const unbound = make(doc);
const off = await peer({definitionProvider: false});
const unsupported = make(doc, [off.client.plugin(uri, 'rust')]);
const handled = view => Object.values(commands).map(command => command(view));
const metadata = {
    package: '@codemirror/lsp-client@6.3.1',
    integrity: 'sha512-8uCLbozDGJKxEHKkPy3np4dNOvN1sLkRogsFkqm9QSK5nWwPktiqIeh+c9PWD1P3PUwnCgwfS1YWWNuuyts/dw==',
    uri, otherUri, doc, otherDoc, capabilities,
    keys: jumpToDefinitionKeymap.map(binding => [binding.key, !!binding.preventDefault]),
    withoutPlugin: handled(unbound), withoutCapability: handled(unsupported),
};
await tick();
assert(!off.wire.some(message => 'id' in message), 'unsupported command sent a request');
unbound.destroy();
unsupported.destroy();
await tick();
off.client.disconnect();

const {client, reply, wire} = await peer(capabilities);
const cases = [
    {name: 'same-file', command: 'definition', result: same, before: '!', key: 'F12', edits: []},
    {name: 'other-file-first', command: 'declaration', result: [other, same],
        edits: [{insert: '頭\n', sync: true}, {insert: '🦊', sync: false}]},
    {name: 'edited-later-location-pending', command: 'definition', result: [same, other],
        edits: [{from: 5, insert: '🦊', sync: false}]},
    {name: 'edited-later-location-synced', command: 'definition', result: [same, other],
        edits: [{from: 5, insert: '🦊', sync: true}]},
    {name: 'unknown-first', command: 'typeDefinition', result: [unknown, same], edits: []},
    {name: 'implementation', command: 'implementation', result: other, edits: []},
    {name: 'null', command: 'definition', result: null, edits: []},
    {name: 'empty', command: 'definition', result: [], edits: []},
];
const traces = [];
for (const step of cases) {
    const jumps = [];
    const listener = uri => EditorView.updateListener.of(update => {
        for (const tr of update.transactions) if (tr.isUserEvent('select.definition')) {
            const {state, scrollIntoView, docChanged} = tr;
            jumps.push({uri, anchor: bytePos(state, state.selection.main.anchor),
                head: bytePos(state, state.selection.main.head), scrollIntoView, docChanged});
        }
    });
    const source = make(doc, [client.plugin(uri, 'rust'), listener(uri), keymap.of(jumpToDefinitionKeymap)]);
    const target = make(otherDoc, [client.plugin(otherUri, 'rust'), listener(otherUri)]);
    source.dispatch({selection: {anchor: 0, head: 8}});
    if (step.before) source.dispatch({changes: {from: doc.length, insert: step.before}});
    await tick();
    wire.length = 0;
    const accepted = step.key
        ? !source.contentDOM.dispatchEvent(new KeyboardEvent('keydown', {
            key: step.key, keyCode: 123, bubbles: true, cancelable: true}))
        : commands[step.command](source);
    await tick();
    const request = wire.at(-1);
    assert(request?.method === `textDocument/${step.command}` && 'id' in request, 'wrong wire request');
    const order = wire.map(message => message.method);
    const edits = [];
    for (const edit of step.edits) {
        const byteFrom = bytePos(target.state, edit.from ?? 0);
        target.dispatch({changes: {from: edit.from ?? 0, insert: edit.insert}});
        if (edit.sync) client.sync();
        edits.push(edit.from === undefined ? edit : {...edit, byteFrom});
    }
    reply(request.id, step.result);
    await tick();
    traces.push({...step, edits, accepted, params: request.params, order, jumps});
    source.destroy();
    target.destroy();
    await tick();
}
client.disconnect();
globalThis.nativeSupport = [metadata, ...traces].map(value => JSON.stringify(value));
