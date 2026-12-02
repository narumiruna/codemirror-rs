// Run with crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs
// <archive-root> <headless-chrome> @codemirror/lsp-client <this-file>.
import {LSPClient, findReferences} from '@codemirror/lsp-client';
import {EditorState, Text} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const assert = (value, message) => { if (!value) throw new Error(message); };
const tick = () => new Promise(resolve => setTimeout(resolve, 0));
const method = 'textDocument/references';
const capabilities = {referencesProvider: true, textDocumentSync: {openClose: true, change: 2}};
const uri = 'file:///memory/src/main.txt', targetUri = 'file:///memory/lib/stored.txt';
const rawUri = 'file:///memory/lib/raw.txt', unknownUri = 'file:///unknown.txt';
const sourceLines = ['s😀\r', 'a\r\nword <-', 'end'];
const targetLines = ['x\ry', 'é😀\r\nitem ->'];
const rawDoc = 'first\r\n😀raw!';
const loc = (uri, line, character, endLine, endCharacter) => ({uri, range: {
    start: {line, character}, end: {line: endLine, character: endCharacter},
}});
const same = loc(uri, 0, 1, 1, 1);
const storedLead = loc(targetUri, 0, 0, 0, 1);
const storedWord = loc(targetUri, 1, 5, 1, 9);
const raw = loc(rawUri, 1, 2, 1, 5);
const unknown = loc(unknownUri, 0, 0, 0, 1);
const bytes = (view, pos) => new TextEncoder().encode(view.state.doc.sliceString(0, pos)).length;
const rows = [{package: '@codemirror/lsp-client@6.3.1',
    integrity: 'sha512-8uCLbozDGJKxEHKkPy3np4dNOvN1sLkRogsFkqm9QSK5nWwPktiqIeh+c9PWD1P3PUwnCgwfS1YWWNuuyts/dw==',
    browser: navigator.userAgent.match(/(?:HeadlessChrome|Chrome)\/([\d.]+)/)?.[1],
    capabilities, uri, targetUri, rawUri, sourceLines, targetLines}];

for (const {name, point, rawSource, result, before} of [
    // The head falls between CR content and the stored LF line break.
    {name: 'stored-source', point: 4, rawSource: false, result: [same, raw]},
    {name: 'mixed-targets', point: 7, rawSource: true,
        result: [unknown, storedLead, storedWord, raw], before: [
            {uri: targetUri, at: 0, insert: '猫\n'},
            // The target had protocol geometry at request time, but its draft now has stored lines.
            {uri: rawUri, at: 11, lines: ['≡\r\n']},
        ]},
]) {
    let receive;
    const wire = [], activations = [];
    const reply = (id, result) => receive(JSON.stringify({jsonrpc: '2.0', id, result}));
    const client = new LSPClient();
    await client.connect({subscribe(fn) { receive = fn; }, unsubscribe() {}, send(raw) {
        const message = JSON.parse(raw);
        if (message.method === 'initialize') queueMicrotask(() => reply(message.id, {capabilities}));
        else if (message.method.startsWith('textDocument/')) wire.push(message);
    }}).initializing;

    function mount(path, doc, head = 0) {
        return new EditorView({parent: document.body,
            state: EditorState.create({doc, selection: {anchor: 0, head},
                extensions: [client.plugin(path, 'plaintext')]}),
            dispatchTransactions(transactions, view) {
                view.update(transactions);
                for (const tr of transactions) {
                    if (!tr.selection || !tr.scrollIntoView) continue;
                    const {anchor, head} = tr.selection.main;
                    activations.push({uri: path, anchor: bytes(view, anchor), head: bytes(view, head),
                        scrollIntoView: tr.scrollIntoView});
                }
            }});
    }
    const source = mount(uri, rawSource ? sourceLines.join('\n') : Text.of(sourceLines), point);
    const target = mount(targetUri, Text.of(targetLines));
    const views = new Map([[uri, source], [targetUri, target], [rawUri, mount(rawUri, rawDoc)]]);
    const panel = () => source.dom.querySelector('.cm-lsp-reference-panel');
    function display() {
        return [...panel().children].map(child => {
            if (child.className === 'cm-lsp-reference-file') return {header: child.textContent};
            const line = child.querySelector('span'), matched = child.querySelector('strong');
            return {line: Number.parseInt(line.textContent),
                before: line.nextSibling === matched ? '' : line.nextSibling.textContent,
                matched: matched.textContent, after: matched.nextSibling?.textContent ?? ''};
        });
    }
    async function activateRows() {
        for (const row of panel().querySelectorAll('.cm-lsp-reference')) {
            row.querySelector('strong').dispatchEvent(new MouseEvent('click', {bubbles: true, cancelable: true}));
            await tick();
        }
        return activations.splice(0);
    }
    await tick();
    const opens = wire.splice(0);
    assert(opens.length === 3 && opens.every(m => m.method === 'textDocument/didOpen'), name);
    const byteOffset = bytes(source, point);
    assert(findReferences(source), 'reference command not handled');
    await tick();
    const request = wire.shift();
    assert(request?.method === method && !wire.length, 'missing reference request');
    // Sample both endpoints using a separate mapping from the same synced snapshots.
    const mapping = client.workspaceMapping();
    const beforeEdits = before?.map(({uri, at, lines, insert}) => {
        const view = views.get(uri);
        const from = bytes(view, at);
        view.dispatch({changes: {from: at, insert: lines ? Text.of(lines) : insert}});
        return {uri, from, lines, insert};
    });
    if (beforeEdits) {
        client.sync();
        await tick();
    }
    const beforeChanges = wire.splice(0);
    assert(beforeChanges.length === (beforeEdits?.length ?? 0) &&
        beforeChanges.every(m => m.method === 'textDocument/didChange'), 'missing target sync');
    reply(request.id, result);
    await tick();
    assert(panel(), 'missing reference panel');
    const mapped = result.map(({uri, range}) => {
        const view = views.get(uri);
        return view ? [bytes(view, mapping.mapPosition(uri, range.start, 1)),
            bytes(view, mapping.mapPosition(uri, range.end, -1))] : null;
    });
    const snapshot = display();
    const first = await activateRows();
    assert(first.length === mapped.filter(Boolean).length, 'missing click navigation');
    let after, latest, displayAfter;
    if (before) {
        const from = mapping.mapPosition(targetUri, storedWord.range.start, 1);
        const insert = 'λ\n';
        after = {from: bytes(target, from), insert};
        target.dispatch({changes: {from, insert}});
        displayAfter = display();
        latest = await activateRows();
        assert(latest.length === first.length, 'missing navigation after edit');
    }
    rows.push({name, rawSource, byteOffset, opens, method: request.method, params: request.params,
        result, beforeEdits, beforeChanges, mapped, display: snapshot, first, after, displayAfter, latest});
    mapping.destroy();
    for (const view of views.values()) view.destroy();
    client.disconnect();
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
