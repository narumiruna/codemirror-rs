// Capture with capture_browser_fixture.mjs. No language server process is used.
import {LSPClient, showSignatureHelp, signatureHelp} from '@codemirror/lsp-client';
import {EditorView, showTooltip} from '@codemirror/view';

const capabilities = {textDocumentSync: 2, signatureHelpProvider: {retriggerCharacters: [',']}};
const doc = '😀f(x)';
const caret = doc.indexOf('(') + 1;
const bytes = text => new TextEncoder().encode(text).length;
const uris = ['file:///memory/a.txt', 'file:///memory/b.txt'];
const rows = [], wire = [];
const client = new LSPClient();
let receive;
const reply = message => receive(JSON.stringify(message));
await client.connect({
    subscribe(callback) { receive = callback; },
    unsubscribe() { receive = undefined; },
    send(raw) {
        const message = JSON.parse(raw);
        wire.push(message);
        if (message.method === 'initialize') {
            queueMicrotask(() => reply({jsonrpc: '2.0', id: message.id, result: {capabilities}}));
        }
    },
}).initializing;

const views = uris.map(uri => new EditorView({doc, selection: {anchor: caret}, parent: document.body,
    extensions: [client.plugin(uri, 'plaintext'), signatureHelp({keymap: false})],
}));
try {
    // Drain the initialization gate and the promise chain used by each reply.
    const drain = () => new Promise(resolve => setTimeout(resolve, 0));
    await drain();
    rows.push({package: '@codemirror/lsp-client@6.3.1',
        integrity: 'sha512-8uCLbozDGJKxEHKkPy3np4dNOvN1sLkRogsFkqm9QSK5nWwPktiqIeh+c9PWD1P3PUwnCgwfS1YWWNuuyts/dw==',
        capabilities, doc, caret: bytes(doc.slice(0, caret)), uris, wire: wire.splice(0)});

    const tooltips = () => views.map(view => {
        const tooltip = view.state.facet(showTooltip)[0];
        if (!tooltip) return null;
        return {label: tooltip.create(view).dom.querySelector('.cm-lsp-signature').textContent,
            anchor: bytes(view.state.doc.sliceString(0, tooltip.pos))};
    });
    async function step(name, action, expectedMethods = []) {
        await drain();
        if (JSON.stringify(wire.map(msg => msg.method)) !== JSON.stringify(expectedMethods)) {
            throw new Error(`${name}: unexpected wire ${JSON.stringify(wire)}`);
        }
        const id = wire.at(-1)?.id;
        rows.push({name, ...action, wire: wire.splice(0), tooltips: tooltips()});
        return id;
    }
    async function invoke(name, editor) {
        if (!showSignatureHelp(views[editor])) throw new Error('signature command declined');
        return step(name, {editor, action: 'invoke'}, ['textDocument/signatureHelp']);
    }
    async function respond(name, id, label) {
        const response = {jsonrpc: '2.0', id, result: label === null ? null : {signatures: [{label}]}};
        reply(response);
        await step(name, {action: 'reply', response});
    }

    const seed = await invoke('seed', 0);
    await respond('show-seed', seed, 'seed(x)');
    const older = await invoke('older-invoked', 0);
    const independent = await invoke('other-editor', 1);
    // No explicit selection. The typed comma starts a newer request on its own.
    const at = 0, insert = ',';
    views[0].dispatch({changes: {from: at, insert}, userEvent: 'input.type'});
    const triggered = await step('newer-triggered', {action: 'type', editor: 0, at, insert},
        ['textDocument/didChange', 'textDocument/signatureHelp']);
    await respond('old-null-does-not-clear', older, null);
    await respond('other-editor-still-accepts', independent, 'other(x)');
    await respond('triggered-replaces', triggered, 'triggered(x)');

    const superseded = await invoke('same-caret-older', 0);
    const newest = await invoke('same-caret-newest', 0);
    await respond('newest-null-clears', newest, null);
    await respond('late-positive-does-not-reopen', superseded, 'stale(x)');
    globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
} finally {
    for (const view of views) view.destroy();
    await Promise.resolve();
    client.disconnect();
}
