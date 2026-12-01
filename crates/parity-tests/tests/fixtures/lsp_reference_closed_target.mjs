// Replay with capture_browser_fixture.mjs and the manifest-verified packages.
// All LSP messages and documents stay in memory.
import {EditorView} from '@codemirror/view';
import {LSPClient, findReferences} from '@codemirror/lsp-client';

const uri = 'file:///project/src/main.rs', target = 'file:///project/vendor/lib.rs';
const doc = '😀alpha beta', targetDoc = 'alpha';
const capabilities = {referencesProvider: true, textDocumentSync: 2};
const location = (uri, start, end) => ({uri, range: {
    start: {line: 0, character: start}, end: {line: 0, character: end},
}});
const live = location(uri, 2, 7), closed = location(target, 0, 5);
const records = [{uri, target, doc, targetDoc, capabilities}];
const tick = () => new Promise(resolve => setTimeout(resolve, 0));
const client = new LSPClient();
let receive, requestReady;
const reply = (id, result) => receive(JSON.stringify({jsonrpc: '2.0', id, result}));
await client.connect({subscribe(fn) { receive = fn; }, unsubscribe() {}, send(raw) {
    const message = JSON.parse(raw);
    if (message.method === 'initialize') queueMicrotask(() => reply(message.id, {capabilities}));
    if (message.method === 'textDocument/references') requestReady.resolve(message);
}}).initializing;
const make = (uri, doc) => new EditorView({doc, parent: document.body,
    extensions: client.plugin(uri, 'rust')});
const source = make(uri, doc), other = make(target, targetDoc);
const panel = () => source.dom.querySelector('.cm-lsp-reference-panel');

async function request() {
    requestReady = Promise.withResolvers();
    if (!findReferences(source)) throw new Error('reference command declined');
    return requestReady.promise;
}
async function record(name, {id, params}, result) {
    const before = panel();
    reply(id, result);
    await tick();
    const after = panel();
    records.push({name, params, result, replaced: before !== after,
        headers: [...after.querySelectorAll('.cm-lsp-reference-file')].map(node => node.textContent),
        matches: [...after.querySelectorAll('.cm-lsp-reference strong')].map(node => node.textContent)});
}

await record('initial', await request(), [location(uri, 8, 12)]);
const closedOnly = await request(), mixed = await request();
other.destroy();
await record('closed-only', closedOnly, [closed]);
await record('mixed', mixed, [closed, live]);
source.destroy();
client.disconnect();
globalThis.nativeSupport = records.map(record => JSON.stringify(record));
