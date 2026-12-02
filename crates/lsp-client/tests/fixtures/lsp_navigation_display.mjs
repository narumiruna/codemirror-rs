// Capture with capture_browser_fixture.mjs. All editors and the peer are in memory.
import {EditorView} from '@codemirror/view';
import {LSPClient, jumpToDeclaration, jumpToDefinition, jumpToImplementation,
    jumpToTypeDefinition} from '@codemirror/lsp-client';

const assert = (condition, message) => { if (!condition) throw Error(message); };
const tick = () => new Promise(resolve => setTimeout(resolve, 0));
const uri = 'file:///memory/source.js', targetUri = 'file:///memory/target.js';
const deniedUri = 'https://example.invalid/never-open';
const doc = 'const 😀name = 0', targetDoc = '// source\n  😀name';
const commands = {definition: jumpToDefinition, declaration: jumpToDeclaration,
    typeDefinition: jumpToTypeDefinition, implementation: jumpToImplementation};
const capabilities = {textDocumentSync: 2,
    ...Object.fromEntries(Object.keys(commands).map(kind => [`${kind}Provider`, true]))};
const loc = (uri, line, start, end) => ({uri, range: {
    start: {line, character: start}, end: {line, character: end}}});
const target = loc(targetUri, 1, 4, 8), same = loc(uri, 0, 8, 12);
const cases = [
    {name: 'detached', kind: 'definition', result: [target, same]},
    {name: 'attached-after-reply', kind: 'declaration', result: target, attach: true},
    {name: 'declined-first', kind: 'typeDefinition', result: [loc(deniedUri, 0, 0, 1), same]},
    {name: 'delayed-current-editor', kind: 'implementation', result: target, prefix: 'longer '},
    {name: 'null', kind: 'definition', result: null},
    {name: 'empty', kind: 'definition', result: []},
];
const traces = [{package: '@codemirror/lsp-client@6.3.1',
    integrity: 'sha512-8uCLbozDGJKxEHKkPy3np4dNOvN1sLkRogsFkqm9QSK5nWwPktiqIeh+c9PWD1P3PUwnCgwfS1YWWNuuyts/dw==',
    uri, targetUri, doc, targetDoc, capabilities, head: 13}];
const bytes = (state, pos) => new TextEncoder().encode(state.sliceDoc(0, pos)).length;

for (const step of cases) {
    let receive, finishDisplay;
    const wire = [], displayed = [], jumps = [];
    const client = new LSPClient();
    const reply = (id, result) => receive(JSON.stringify({jsonrpc: '2.0', id, result}));
    await client.connect({subscribe(fn) { receive = fn; }, unsubscribe() {}, send(raw) {
        const message = JSON.parse(raw);
        if (message.method === 'initialize') queueMicrotask(() => reply(message.id, {capabilities}));
        else if (message.method.startsWith('textDocument/')) wire.push(message);
    }}).initializing;
    const listen = uri => EditorView.updateListener.of(update => {
        for (const tr of update.transactions) if (tr.isUserEvent('select.definition')) {
            const {state, scrollIntoView, docChanged} = tr;
            const {anchor, head} = state.selection.main;
            jumps.push({uri, anchor: bytes(state, anchor), head: bytes(state, head), scrollIntoView, docChanged});
        }
    });
    const source = new EditorView({doc, extensions: [client.plugin(uri, 'javascript'), listen(uri)],
        parent: document.body});
    source.dispatch({selection: {anchor: 0, head: 11}});
    client.workspace.displayFile = uri => {
        displayed.push(uri);
        return uri === targetUri ? new Promise(resolve => { finishDisplay = resolve; }) : Promise.resolve(null);
    };
    await tick();
    assert(!client.workspace.getFile(targetUri), 'target already present at request time');
    assert(commands[step.kind](source), 'command not handled');
    await tick();
    const [open, request] = wire.splice(0);
    assert(open?.method === 'textDocument/didOpen' && open.params.textDocument.uri === uri, 'wrong open');
    assert(request?.method === `textDocument/${step.kind}`, 'wrong request');
    reply(request.id, step.result);
    await tick();
    const beforeDisplay = jumps.length;
    let editor;
    if (finishDisplay) {
        const extensions = [listen(targetUri)];
        if (step.attach) extensions.push(client.plugin(targetUri, 'javascript'));
        editor = new EditorView({doc: targetDoc, extensions, parent: document.body});
        if (step.prefix) editor.dispatch({changes: {from: 0, insert: step.prefix}});
        finishDisplay(editor);
    }
    await tick();
    traces.push({...step, open, method: request.method, params: request.params, displayed, beforeDisplay,
        hostMessages: wire.slice(), jumps});
    source.destroy();
    editor?.destroy();
    await tick();
    client.disconnect();
}

globalThis.nativeSupport = traces.map(value => JSON.stringify(value));
