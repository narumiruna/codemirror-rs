// Replay with capture_browser_fixture.mjs, the pinned lsp-client, and no server process.
import {EditorView, getDialog} from '@codemirror/view';
import {LSPClient, renameSymbol} from '@codemirror/lsp-client';

const uri = name => `file:///workspace/${name}.js`;
const docs = [[uri('source'), 'let foo = 1'], [uri('live'), '😀 foo?'],
    [uri('closed'), 'foo'], [uri('empty'), 'foo']];
const capabilities = {renameProvider: true, textDocumentSync: 2};
const caret = 5, newName = 'bar', prefix = 'é';
const wire = [], applied = [];
const tick = () => new Promise(resolve => setTimeout(resolve, 0));
const client = new LSPClient();
let receive;
const reply = (id, result) => receive(JSON.stringify({jsonrpc: '2.0', id, result}));
await client.connect({subscribe(callback) { receive = callback; }, unsubscribe() {}, send(raw) {
    const message = JSON.parse(raw);
    if (message.method === 'initialize') queueMicrotask(() => reply(message.id, {capabilities}));
    else wire.push(message);
}}).initializing;
wire.length = 0;

const views = docs.map(([uri, doc], index) => new EditorView({doc, parent: document.body,
    selection: {anchor: index === 0 ? caret : 0}, extensions: [client.plugin(uri, 'javascript'),
        EditorView.updateListener.of(update => {
            if (update.transactions.some(tr => tr.isUserEvent('rename')))
                applied.push([uri, update.state.doc.toString()]);
        })]}));
await tick();
const opened = wire.splice(0);
if (!renameSymbol(views[0])) throw Error('rename did not open');
const form = getDialog(views[0], 'cm-lsp-rename-panel').dom.querySelector('form');
form.elements.namedItem('name').value = newName;
form.requestSubmit(form.querySelector('button[type=submit]'));
await tick();
const request = wire.shift();
if (request?.method !== 'textDocument/rename' || wire.length) throw Error('expected one rename');

views[2].destroy();
await tick();
const closed = wire.splice(0);
views[1].dispatch({changes: {from: 0, insert: prefix}});
const edit = (from, to) => ({range: {start: {line: 0, character: from},
    end: {line: 0, character: to}}, newText: newName});
const result = {changes: {[uri('source')]: [edit(4, 7)], [uri('closed')]: [edit(0, 3)],
    [uri('missing')]: [edit(0, 3)], [uri('empty')]: [], [uri('live')]: [edit(3, 6)]}};
reply(request.id, result);
await tick();
client.sync();
await tick();
const synced = wire.splice(0);
for (const index of [0, 1, 3]) views[index].destroy();
await tick();
client.disconnect();
applied.sort(([a], [b]) => a < b ? -1 : a > b ? 1 : 0);
globalThis.nativeSupport = [JSON.stringify({package: '@codemirror/lsp-client@6.3.1',
    integrity: 'sha512-8uCLbozDGJKxEHKkPy3np4dNOvN1sLkRogsFkqm9QSK5nWwPktiqIeh+c9PWD1P3PUwnCgwfS1YWWNuuyts/dw==',
    docs, capabilities, caret, newName, opened, request, closed, prefix, result, applied, synced})];
