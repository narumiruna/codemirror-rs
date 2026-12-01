// Replay with capture_browser_fixture.mjs and the SHA-512-pinned packages.
// The stock reference command talks only to an in-memory JSON-RPC peer.
import {EditorView} from '@codemirror/view';
import {LSPClient, findReferences} from '@codemirror/lsp-client';

const assert = (condition, message) => { if (!condition) throw Error(message); };
const uri = 'file:///project/source.rs', target = 'file:///project/target.rs';
const doc = 'find here', targetDoc = 'p😀 alpha omega';
const capabilities = {referencesProvider: true, textDocumentSync: 2};
const location = (start, end) => ({uri: target, range: {
    start: {line: 0, character: start}, end: {line: 0, character: end},
}});
const selection = {anchor: 7};
const trace = [{package: '@codemirror/lsp-client@6.3.1',
    integrity: 'sha512-8uCLbozDGJKxEHKkPy3np4dNOvN1sLkRogsFkqm9QSK5nWwPktiqIeh+c9PWD1P3PUwnCgwfS1YWWNuuyts/dw==',
    uri, target, doc, targetDoc, selection, capabilities}];
const tick = () => new Promise(resolve => setTimeout(resolve, 0));
const byteLength = value => new TextEncoder().encode(value).length;

async function scenario(name, range, before, after = []) {
    let receive, request;
    const changes = [];
    const reply = (id, result) => receive(JSON.stringify({jsonrpc: '2.0', id, result}));
    const client = new LSPClient();
    await client.connect({subscribe(fn) { receive = fn; }, unsubscribe() {}, send(raw) {
        const message = JSON.parse(raw);
        if (message.method === 'initialize') queueMicrotask(() => reply(message.id, {capabilities}));
        if (message.method === 'textDocument/references') request = message;
        if (message.method === 'textDocument/didChange') changes.push(message.params);
    }}).initializing;
    const sourceView = new EditorView({doc, selection, parent: document.body,
        extensions: client.plugin(uri, 'rust')});
    const targetView = new EditorView({doc: targetDoc, parent: document.body,
        extensions: client.plugin(target, 'rust')});
    function apply(edits) {
        for (const [from, to, insert, sync] of edits) {
            targetView.dispatch({changes: {from, to, insert}});
            if (sync) client.sync();
        }
    }
    try {
        assert(findReferences(sourceView), 'reference command declined');
        await tick();
        assert(request, 'missing reference request');
        const result = [range];
        apply(before);
        reply(request.id, result);
        await tick();
        const row = sourceView.dom.querySelector('.cm-lsp-reference');
        assert(row, `missing reference row: ${name}`);
        const line = row.querySelector('span'), match = row.querySelector('strong');
        const preview = {line: Number.parseInt(line.textContent),
            before: line.nextSibling === match ? '' : line.nextSibling.textContent,
            matched: match.textContent, after: match.nextSibling?.textContent ?? ''};
        async function activate() {
            const event = new KeyboardEvent('keydown', {key: 'Enter', keyCode: 13,
                bubbles: true, cancelable: true});
            row.dispatchEvent(event);
            assert(event.defaultPrevented, `reference activation declined: ${name}`);
            await tick();
            return byteLength(targetView.state.sliceDoc(0, targetView.state.selection.main.head));
        }
        const first = await activate();
        apply(after);
        const latest = await activate();
        trace.push({name, params: request.params, result, before, after, changes, preview, first, latest});
    } finally {
        sourceView.destroy();
        targetView.destroy();
        client.disconnect();
    }
}

await scenario('right-of-pending-insert-at-start', location(4, 9), [[4, 4, 'é', false]]);
await scenario('left-of-synced-insert-at-end', location(4, 9), [[9, 9, '🐈', true]]);
await scenario('interior-replacement-and-live-activation', location(4, 9),
    [[6, 8, 'ö', true], [5, 5, '😀', false]], [[4, 4, 'é!', false], [9, 10, '?', false]]);
await scenario('wholly-deleted-reference', location(4, 9), [[3, 10, '', false]]);
await scenario('empty-reference-with-coincident-insertion', location(4, 4), [[4, 4, 'é', false]]);
globalThis.nativeSupport = trace.map(value => JSON.stringify(value));
