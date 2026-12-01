// Run with a curl stub first on PATH to disable the pin loader's download fallback.
// node lsp_completion_snippet.mjs <npm-archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = realpathSync(mkdtempSync(join(tmpdir(), 'lsp-completion-snippet-')));
try {
    const {pins, load} = pinnedModules(resolve(process.argv[2]), root);
    const {LSPClient, LSPPlugin, serverCompletionSource} = await load('@codemirror/lsp-client');
    const {EditorState} = await load('@codemirror/state');
    const {indentUnit} = await load('@codemirror/language');
    const {CompletionContext, nextSnippetField} = await load('@codemirror/autocomplete');
    const uri = 'file:///snippet.txt';
    const doc = '😀\n  go!';
    const caret = doc.indexOf('!');
    const bytes = (text, offset) => Buffer.byteLength(text.slice(0, offset));
    const range = (line, start, end) => ({start: {line, character: start}, end: {line, character: end}});
    const editRange = range(1, 2, 4);
    const cases = [
        ['linked-bare-stops', {insertText: 'fn($1, ${1:λ}, $2)$0', insertTextFormat: 2}],
        ['numeric-order', {insertText: '$10 / ${2:二} / $01 / $0', insertTextFormat: 2}],
        ['literal-escapes', {insertText: '\\$1 \\\\ $3 ${1:\\$arg} \\} $0', insertTextFormat: 2}],
        ['escaped-dollar-not-reprocessed', {insertText: String.raw`\$12 \\$2 $0`, insertTextFormat: 2}],
        ['other-characters-pass-through', {insertText: String.raw`\{\q $١\} $0`, insertTextFormat: 2}],
        ['list-default-multiline', {textEditText: 'if (${1:条件}) {\n\t$2\n}$0'}, {editRange, insertTextFormat: 2}],
        ['explicit-plain-override', {insertText: '$1', insertTextFormat: 1}, {editRange, insertTextFormat: 2}],
        ['text-edit-precedes-insert-text', {
            textEdit: {range: editRange, newText: 'apply(${1:🎯})$0'}, insertText: 'ignored', insertTextFormat: 2,
        }],
        ['snippet-does-not-apply-side-edits-or-commands', {
            insertText: 'use(${1:x})$0', insertTextFormat: 2,
            additionalTextEdits: [{range: range(0, 0, 0), newText: 'ignored\n'}],
            command: {title: 'Ignored command', command: 'fixture.never-execute'},
        }],
    ];
    let receive, params, response;
    const reply = (id, result) => queueMicrotask(() => receive(JSON.stringify({jsonrpc: '2.0', id, result})));
    const client = new LSPClient();
    await client.connect({
        subscribe(callback) { receive = callback; },
        unsubscribe(callback) { assert.equal(receive, callback); },
        send(raw) {
            const message = JSON.parse(raw);
            if (message.method === 'initialize') {
                reply(message.id, {capabilities: {completionProvider: {}}});
            } else if (message.method === 'textDocument/completion') {
                params = message.params;
                reply(message.id, response);
            } else {
                assert.ok(['initialized', 'textDocument/didOpen', 'textDocument/didClose'].includes(message.method));
            }
        },
    }).initializing;
    try {
        const pin = name => {
            const {version, integrity} = pins.get(name);
            return {name, version, integrity};
        };
        console.log(JSON.stringify({pins: ['@codemirror/lsp-client', '@codemirror/autocomplete'].map(pin),
            uri, doc, caret: bytes(doc, caret), indent: '    '}));
        for (const [name, fields, itemDefaults] of cases) {
            const view = {
                state: EditorState.create({doc, selection: {anchor: caret},
                    extensions: [EditorState.allowMultipleSelections.of(true), indentUnit.of('    ')]}),
                plugin: () => plugin,
                dispatch: tr => { view.state = tr.state; },
            };
            const plugin = new LSPPlugin(view, {client, uri, languageID: 'plaintext'});
            try {
                response = {isIncomplete: false, itemDefaults, items: [{label: 'choice', ...fields}]};
                const result = await serverCompletionSource(new CompletionContext(view.state, caret, true, view));
                assert.deepEqual(params, {position: {line: 1, character: 4}, textDocument: {uri}, context: {triggerKind: 1}});
                const option = result.options[0];
                let accepted = null;
                if (typeof option.apply === 'function') {
                    option.apply(view, option, result.from, result.to);
                    const text = view.state.doc.toString();
                    const selections = [];
                    do {
                        selections.push(view.state.selection.ranges.map(({from, to}) => [bytes(text, from), bytes(text, to)]));
                    } while (nextSnippetField(view));
                    accepted = {text, selections};
                }
                console.log(JSON.stringify({name, params, response,
                    range: [bytes(doc, result.from), bytes(doc, result.to)], accepted}));
            } finally {
                plugin.destroy();
            }
        }
    } finally {
        await Promise.resolve();
        client.disconnect();
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
