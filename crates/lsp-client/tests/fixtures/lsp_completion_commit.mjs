// Run with capture_browser_fixture.mjs (see lsp_completion_commit.md).
import {autocompletion, completionStatus, currentCompletions, selectedCompletion,
    setSelectedCompletion, startCompletion} from '@codemirror/autocomplete';
import {LSPClient, serverCompletionSource} from '@codemirror/lsp-client';
import {EditorState} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const assert = (ok, message) => { if (!ok) throw new Error(message); };
const turn = () => new Promise(resolve => setTimeout(resolve, 10));
const uri = 'file:///memory/commit.txt', doc = '// old\n😀pr';
const caret = doc.length;
const bytes = (text, pos) => new TextEncoder().encode(text.sliceString(0, pos)).length;
const range = (line, start, end) => ({start: {line, character: start}, end: {line, character: end}});
const capabilities = {completionProvider: {resolveProvider: true}, textDocumentSync: 2};
const rows = [{pins: [
    ['@codemirror/lsp-client', '6.3.1', 'sha512-8uCLbozDGJKxEHKkPy3np4dNOvN1sLkRogsFkqm9QSK5nWwPktiqIeh+c9PWD1P3PUwnCgwfS1YWWNuuyts/dw=='],
    ['@codemirror/autocomplete', '6.20.4', 'sha512-yF8RhOf2SXlg00+qtupzLhrglcas61boqaONiNcbPIebHCpJocpqTBA6dyrtUrQO47hqyTdeob/3XnYilT7TaQ=='],
], uri, doc, caret: new TextEncoder().encode(doc).length, capabilities}];

const sideEdit = {range: range(0, 3, 6), newText: 'import'};
const widerEdit = {range: range(1, 0, 4), newText: 'print'};
for (const {name, key, expectCommit, firstItem, item = {}, incomplete = false, before = [], ctrlKey = false} of [
    {name: 'inherited', key: '.', expectCommit: true},
    {name: 'unmatched', key: ',', expectCommit: false},
    {name: 'override-match', key: ';', item: {commitCharacters: [';']}, expectCommit: true},
    {name: 'override-replaces', key: '.', item: {commitCharacters: [';']}, expectCommit: false},
    {name: 'empty-override', key: '.', item: {commitCharacters: []}, expectCommit: false},
    {name: 'one-bmp-unit', key: 'é', expectCommit: true},
    {name: 'surrogate-pair', key: '🦊', expectCommit: false},
    {name: 'multi-unit-key', key: 'Enter', expectCommit: false},
    {name: 'modified-key', key: '.', ctrlKey: true, expectCommit: false},
    {name: 'incomplete-untouched', key: '.', incomplete: true, expectCommit: true},
    {name: 'reused-mapped-side-edit', key: '.', item: {additionalTextEdits: [sideEdit]},
        before: [{from: 0, to: 0, insert: 'α'}, {from: caret, to: caret, insert: 'i'}], expectCommit: true},
    {name: 'reused-touched-side-edit', key: '.', item: {additionalTextEdits: [sideEdit]},
        before: [{from: 3, to: 4, insert: 'O'}, {from: caret, to: caret, insert: 'i'}], expectCommit: true},
    {name: 'snippet', key: '(', item: {insertText: 'print(${1:arg})$0', insertTextFormat: 2,
        commitCharacters: ['('], additionalTextEdits: [sideEdit]}, expectCommit: true},
    {name: 'default-range-over-item', key: '.', item: {textEdit: widerEdit}, expectCommit: true},
    {name: 'retained-default-range-over-item', key: '.',
        item: {textEdit: widerEdit, additionalTextEdits: [sideEdit]},
        before: [{from: 0, to: 0, insert: 'α'}, {from: caret, to: caret, insert: 'i'}], expectCommit: true},
    {name: 'first-item-range-over-later-item', key: '.',
        firstItem: {label: 'private', textEdit: {range: range(1, 2, 4), newText: 'private'}},
        item: {textEdit: widerEdit}, expectCommit: true},
    {name: 'default-range-over-snippet-item', key: '.', item: {insertTextFormat: 2,
        textEdit: {...widerEdit, newText: 'print(${1:arg})$0'}}, expectCommit: true},
]) {
    const result = {isIncomplete: incomplete,
        itemDefaults: {commitCharacters: ['.', 'é', '🦊', 'Enter'],
            ...(firstItem ? {} : {editRange: range(1, 2, 4)})},
        items: [...(firstItem ? [firstItem] : []), {label: 'print', data: {unresolved: true}, ...item}]};
    const client = new LSPClient();
    let receive, pending;
    const methods = [];
    const reply = (id, value) => receive(JSON.stringify({jsonrpc: '2.0', id, result: value}));
    await client.connect({subscribe(fn) { receive = fn; }, unsubscribe() {}, send(raw) {
        const message = JSON.parse(raw);
        methods.push(message.method);
        if (message.method === 'initialize') queueMicrotask(() => reply(message.id, {capabilities}));
        if (message.method === 'textDocument/completion') pending = message;
    }}).initializing;

    const view = new EditorView({parent: document.body, state: EditorState.create({doc,
        selection: {anchor: caret}, extensions: [client.plugin(uri, 'plaintext'),
            autocompletion({override: [serverCompletionSource], activateOnTyping: false,
                interactionDelay: 10_000, updateSyncTime: 0})]})});
    const edits = before.map(({from, to, insert}) => ({from: bytes(view.state.doc, from),
        to: bytes(view.state.doc, to), insert}));
    try {
        assert(startCompletion(view), `${name}: completion did not start`);
        for (let i = 0; !pending && i < 25; i++) await turn();
        assert(pending, `${name}: no request`);
        reply(pending.id, result);
        for (let i = 0; completionStatus(view.state) !== 'active' && i < 25; i++) await turn();
        if (before.length) view.dispatch({changes: before, userEvent: 'input.type'});
        assert(completionStatus(view.state) === 'active', `${name}: inactive completion`);
        if (firstItem) {
            const index = currentCompletions(view.state).findIndex(option => option.displayLabel === 'print');
            assert(index >= 0, `${name}: missing later option`);
            view.dispatch({effects: setSelectedCompletion(index)});
        }
        assert(selectedCompletion(view.state)?.displayLabel === 'print', `${name}: wrong selection`);
        const beforeKey = view.state.doc;
        const event = new KeyboardEvent('keydown', {key, ctrlKey, bubbles: true, cancelable: true});
        const unconsumed = view.contentDOM.dispatchEvent(event);
        const after = view.state.doc.toString();
        const committed = beforeKey !== view.state.doc;
        assert(committed === expectCommit, `${name}: unexpected commit state: ${after}`);
        if (item.textEdit) assert(after.includes('😀print'), `${name}: used the wider item range`);
        assert(unconsumed && !event.defaultPrevented, `${name}: key consumed`);
        assert(methods.filter(method => method === 'textDocument/completion').length === 1 &&
            !methods.includes('completionItem/resolve'), `${name}: unexpected requery or resolve`);
        const selection = view.state.selection.main;
        rows.push({name, key, ctrlKey, result, ...(firstItem ? {itemIndex: 1} : {}),
            before: edits, params: pending.params,
            beforeKey: beforeKey.toString(), after, committed, unconsumed,
            selection: [bytes(view.state.doc, selection.from), bytes(view.state.doc, selection.to)]});
    } finally {
        view.destroy();
        client.disconnect();
    }
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
