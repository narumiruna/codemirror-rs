// Capture with capture_browser_fixture.mjs. The LSP peer only exchanges JSON in memory.
import {EditorState} from '@codemirror/state';
import {EditorView, showTooltip} from '@codemirror/view';
import {LSPClient, showSignatureHelp, signatureHelp} from '@codemirror/lsp-client';

const uri = 'file:///memory/signature', otherUri = 'file:///memory/other';
const source = '😀f(x)', caret = 4;
const caps = {textDocumentSync: 2, signatureHelpProvider: {}};
const seed = {signatures: [{label: 'seed(x)'}]};
const replacement = {signatures: [{label: 'replacement(x)'}]};
const byte = text => new TextEncoder().encode(text).length;
const scenarios = [
    {name: 'moved-caret', steps: [{selection: 2}], result: replacement},
    {name: 'same-explicit-caret', steps: [{selection: caret}], result: replacement},
    {name: 'null-reply-after-selection', steps: [{selection: 2}], result: null},
    {name: 'edit-then-selection-in-batch', steps: [{prefix: 'é'}, {selection: 5}], result: replacement},
    {name: 'document-only', steps: [{prefix: 'é'}], result: replacement},
    {name: 'other-editor-selection', steps: [{other: 1}], result: replacement},
];

async function run({name, steps, result}) {
    const requests = [];
    let receive;
    const client = new LSPClient();
    const reply = (id, result) => receive(JSON.stringify({jsonrpc: '2.0', id, result}));
    await client.connect({subscribe(fn) { receive = fn; }, unsubscribe() {}, send(raw) {
        const message = JSON.parse(raw);
        if (message.method === 'initialize') reply(message.id, {capabilities: caps});
        else if (message.method === 'textDocument/signatureHelp') requests.push(message);
    }}).initializing;
    const view = new EditorView({state: EditorState.create({doc: source, selection: {anchor: caret},
        extensions: [client.plugin(uri, 'plaintext'), signatureHelp({keymap: false})]}), parent: document.body});
    const other = new EditorView({doc: 'xx', extensions: client.plugin(otherUri, 'plaintext'), parent: document.body});
    const display = () => {
        const tooltip = view.state.facet(showTooltip)[0];
        return tooltip ? {anchor: byte(view.state.sliceDoc(0, tooltip.pos)),
            label: tooltip.create(view).dom.querySelector('.cm-lsp-signature').textContent} : null;
    };
    async function request() {
        const count = requests.length;
        if (!showSignatureHelp(view)) throw new Error('signature command declined');
        await Promise.resolve();
        if (requests.length !== count + 1) throw new Error('missing signature request');
        return requests.at(-1);
    }
    try {
        reply((await request()).id, seed);
        await Promise.resolve();
        await Promise.resolve();
        const initial = display();
        const pending = await request();
        let state = view.state;
        const edits = [], transactions = [];
        for (const step of steps) {
            if ('other' in step) {
                other.dispatch({selection: {anchor: step.other}});
                edits.push(step);
                continue;
            }
            const spec = 'prefix' in step ? {changes: {from: 0, insert: step.prefix}}
                : {selection: {anchor: step.selection}};
            edits.push('prefix' in step ? step : {selection: byte(state.sliceDoc(0, step.selection))});
            const transaction = state.update(spec);
            transactions.push(transaction);
            state = transaction.state;
        }
        if (transactions.length) view.update(transactions);
        const beforeReply = display();
        reply(pending.id, result);
        await Promise.resolve();
        await Promise.resolve();
        const afterReply = display();
        const fresh = await request();
        reply(fresh.id, {signatures: [{label: 'fresh(x)'}]});
        await Promise.resolve();
        await Promise.resolve();
        const afterFresh = display();
        if (!initial || !beforeReply || !afterReply || !afterFresh) throw new Error(`missing tooltip: ${name}`);
        return {name, edits, result, params: pending.params, freshParams: fresh.params,
            initial, beforeReply, afterReply, afterFresh};
    } finally {
        view.destroy();
        other.destroy();
        client.disconnect();
    }
}

const rows = [];
for (const scenario of scenarios) rows.push(await run(scenario));
globalThis.nativeSupport = [{package: '@codemirror/lsp-client@6.3.1',
    integrity: 'sha512-8uCLbozDGJKxEHKkPy3np4dNOvN1sLkRogsFkqm9QSK5nWwPktiqIeh+c9PWD1P3PUwnCgwfS1YWWNuuyts/dw==',
    uri, otherUri, source, caret: byte(source.slice(0, caret)), caps, seed,
    fresh: {signatures: [{label: 'fresh(x)'}]}}, ...rows].map(row => JSON.stringify(row));
