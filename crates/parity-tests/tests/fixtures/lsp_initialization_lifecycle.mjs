// Replay with capture_browser_fixture.mjs and the SHA-512-pinned packages.
// The peer holds the initialize reply in memory until the test releases it.
import {EditorView} from '@codemirror/view';
import {LSPClient} from '@codemirror/lsp-client';

const keptUri = 'file:///kept.rs', cycledUri = 'file:///cycled.rs', temporaryUri = 'file:///temporary.rs';
const capabilities = {textDocumentSync: 2};
const client = new LSPClient();
const wire = [], trace = [];
let receive, initialize;
const peer = {
    subscribe(callback) { receive = callback; },
    unsubscribe() { receive = undefined; },
    send(raw) {
        const message = JSON.parse(raw);
        if (message.method === 'initialize') {
            initialize = message.id;
            // This fixture compares lifecycle traffic, not initialize capabilities.
            delete message.params;
        }
        wire.push(message);
    },
};
const open = (uri, doc) => new EditorView({doc, extensions: client.plugin(uri, 'rust')});
const edit = (view, insert) => view.dispatch({changes: {from: 0, insert}});
async function step(name) {
    await Promise.resolve();
    trace.push({name, wire: wire.splice(0)});
}

const kept = open(keptUri, '🦊' + 'x'.repeat(1021));
const first = open(cycledUri, 'old');
edit(kept, 'é');
await step('before-connect');
client.connect(peer);
const ready = client.initializing;
await step('initialize');
client.sync();
await step('first-pending-sync');
edit(first, 'discarded ');
first.destroy();
const temporary = open(temporaryUri, 'temporary');
temporary.destroy();
const reopened = open(cycledUri, 'new');
edit(reopened, '中');
client.sync();
await step('second-pending-sync');
edit(kept, '→');
receive(JSON.stringify({jsonrpc: '2.0', id: initialize, result: {capabilities}}));
await ready;
client.sync();
await step('initialized-and-flushed');
client.sync();
await step('idle');
kept.destroy();
reopened.destroy();
await step('close');
client.disconnect();

globalThis.nativeSupport = trace.map(value => JSON.stringify(value));
