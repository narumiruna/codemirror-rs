// Replay with capture_browser_fixture.mjs and the SHA-512-pinned lsp-client.
// No process or file is opened by the client. The peer is an in-memory transport.
import {EditorState} from '@codemirror/state';
import {EditorView, getDialog, keymap} from '@codemirror/view';
import {LSPClient, renameKeymap, renameSymbol} from '@codemirror/lsp-client';

const assert = (condition, message) => { if (!condition) throw Error(message); };
const tick = () => new Promise(resolve => setTimeout(resolve, 0));
const uri = 'file:///workspace/rename.txt';
const doc = '😀aa$bb  ++  cc$dd';
const first = doc.indexOf('$') + 1, second = doc.lastIndexOf('$') + 1;
const noWord = doc.indexOf('++') + 1, prefix = 'added\n', newName = 'new$name';
const className = 'cm-lsp-rename-panel';
const capabilities = {textDocumentSync: 2, renameProvider: {}};
const phrases = {'New name': 'Name to use', rename: 'Apply rename'};
const byte = pos => new TextEncoder().encode(doc.slice(0, pos)).length;
const make = (extensions = []) => new EditorView({doc, selection: {anchor: 0, head: first},
    parent: document.body, extensions: [EditorState.languageData.of(() => [{wordChars: '$'}]),
        EditorState.phrases.of(phrases), keymap.of(renameKeymap), ...extensions]});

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

const unbound = make(), off = await peer({renameProvider: false});
const unsupported = make([off.client.plugin(uri, 'text')]);
const withoutPlugin = renameSymbol(unbound), withoutCapability = renameSymbol(unsupported);
await tick();
assert(!off.wire.some(message => message.method === 'textDocument/rename'), 'unsupported rename sent');
unbound.destroy();
unsupported.destroy();
await tick();
off.client.disconnect();

const {client, reply, wire} = await peer(capabilities);
const view = make([client.plugin(uri, 'text')]);
await tick();
wire.length = 0;
view.dispatch({selection: {anchor: noWord}});
const withoutWord = renameSymbol(view);
view.dispatch({selection: {anchor: 0, head: first}});
const key = (element, key, keyCode) => !element.dispatchEvent(new KeyboardEvent('keydown',
    {key, keyCode, bubbles: true, cancelable: true}));
const accepted = key(view.contentDOM, 'F2', 113);
const dialog = () => getDialog(view, className);
const original = dialog(), input = original?.dom.querySelector('[name=name]');
assert(input, 'F2 did not open the rename dialog');
const opened = {value: input.value, label: input.labels[0].textContent.replace(/: $/, ''),
    submit: original.dom.querySelector('[type=submit]').textContent, name: input.name,
    top: !!original.top};
input.value = 'discard me';
view.dispatch({selection: {anchor: second}});
const refreshed = renameSymbol(view);
const refresh = {sameDialog: dialog() === original, value: input.value,
    selected: [input.selectionStart, input.selectionEnd]};
const cancel = key(input, 'Escape', 27);
await tick();
const afterCancel = {closed: !dialog(), wire: wire.map(message => message.method)};

// The prompt opened over the second word. Submission uses the current word,
// after a document-only edit, not the word or position it initially showed.
assert(renameSymbol(view), 'could not reopen rename dialog');
const next = dialog();
view.dispatch({selection: {anchor: 0, head: first}});
view.dispatch({changes: {from: 0, insert: prefix}});
const form = next.dom.querySelector('form');
form.elements.namedItem('name').value = newName;
form.dispatchEvent(new Event('submit', {bubbles: true, cancelable: true}));
await tick();
const request = wire.at(-1);
assert(request?.method === 'textDocument/rename', 'submission did not send rename');
reply(request.id, null);
await tick();
const result = {closed: !dialog(), order: wire.map(message => message.method),
    params: request.params, draft: view.state.doc.toString()};
view.destroy();
await tick();
client.disconnect();
globalThis.nativeSupport = [JSON.stringify({uri, doc, capabilities, phrases, first: byte(first),
    second: byte(second), noWord: byte(noWord), prefix, newName, className,
    bindings: renameKeymap.map(({key, preventDefault}) => [key, !!preventDefault]),
    withoutPlugin, withoutCapability, withoutWord, accepted, opened, refreshed, refresh,
    cancel, afterCancel, result})];
