// Put a curl stub first on PATH to disable the pin loader's download fallback.
// node lsp_completion_custom_validity.mjs <npm-archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = realpathSync(mkdtempSync(join(tmpdir(), 'lsp-completion-custom-validity-')));
try {
    const {pins, load} = pinnedModules(resolve(process.argv[2]), root);
    const {LSPClient, LSPPlugin, serverCompletion, serverCompletionSource} = await load('@codemirror/lsp-client');
    const {Compartment, EditorState} = await load('@codemirror/state');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const pin = pins.get('@codemirror/lsp-client');
    const uri = 'file:///fixture.txt', doc = '😀 pre\n// imports\n', caret = doc.indexOf('\n');
    const bytes = pos => Buffer.byteLength(doc.slice(0, pos));
    const capabilities = {completionProvider: {}, textDocumentSync: 2};
    // Use explicitly anchored expressions, as the picker tests the entire filter range.
    const patterns = {hyphen: '^pre(?:-[a-z]*)?$', letters: '^[a-z]+$'};
    const flags = {hyphen: 'i', letters: ''};
    const tests = ['pre', 'pre-', 'PRE-f', 'another', '', 'pre-3', 'pre-x!'];
    const items = [{label: 'replacement', additionalTextEdits: [{range: {
        start: {line: 1, character: 3}, end: {line: 1, character: 10},
    }, newText: 'use replacement'}]}];
    const cases = [
        {name: 'stock', config: [], insert: '-f'},
        {name: 'array-custom', config: ['hyphen'], insert: '-f', response: items},
        {name: 'custom-rejects-stock-input', config: ['hyphen'], insert: 'x'},
        {name: 'first-expression-wins', config: ['hyphen', 'letters'], insert: '-f'},
        {name: 'reversed-expression-order', config: ['letters', 'hyphen'], insert: '-f'},
        {name: 'incomplete', config: ['hyphen'], response: {isIncomplete: true, items}, insert: '-f'},
        {name: 'empty-list', config: ['hyphen'], response: []},
        {name: 'removed-before-reply', config: ['hyphen'], reconfigure: [], insert: '-f'},
        {name: 'added-before-reply', config: [], reconfigure: ['hyphen'], insert: '-f'},
    ];
    const extensions = config => config.map(key => serverCompletion({validFor: new RegExp(patterns[key], flags[key])}));
    let receive, params, respond;
    const client = new LSPClient();
    const reply = (id, result) => queueMicrotask(() => receive(JSON.stringify({jsonrpc: '2.0', id, result})));
    await client.connect({
        subscribe(callback) { receive = callback; },
        unsubscribe(callback) { assert.equal(receive, callback); },
        send(raw) {
            const message = JSON.parse(raw);
            if (message.method === 'initialize') {
                reply(message.id, {capabilities});
            } else if (message.method === 'textDocument/completion') {
                params = message.params;
                respond(message.id);
            } else {
                assert.ok(['initialized', 'textDocument/didOpen', 'textDocument/didClose'].includes(message.method));
            }
        },
    }).initializing;
    const observations = completion => ({source: completion.validFor?.source ?? null,
        flags: completion.validFor?.flags ?? null,
        tests: tests.map(text => completion.validFor?.test(text) ?? null)});
    try {
        console.log(JSON.stringify({package: `${pin.name}@${pin.version}`, integrity: pin.integrity,
            uri, doc, caret: bytes(caret), capabilities, patterns, flags, tests}));
        for (const {name, config, reconfigure, insert, response = {isIncomplete: false, items}} of cases) {
            const compartment = new Compartment();
            const view = {
                state: EditorState.create({doc, selection: {anchor: caret}, extensions: compartment.of(extensions(config))}),
                plugin: () => plugin,
                dispatch(...specs) { this.state = this.state.update(...specs).state; },
            };
            const plugin = new LSPPlugin(view, {client, uri, languageID: 'plaintext'});
            try {
                const request = () => serverCompletionSource(new CompletionContext(view.state, caret, true, view));
                respond = id => {
                    if (reconfigure) view.dispatch({effects: compartment.reconfigure(extensions(reconfigure))});
                    reply(id, response);
                };
                let completion = await request();
                const validity = observations(completion);
                const initialParams = params;
                let next = null;
                if (reconfigure) {
                    respond = id => reply(id, response);
                    next = observations(await request());
                    assert.deepEqual(params, initialParams);
                }
                let accepted = null;
                if (insert !== undefined) {
                    const tr = view.state.update({changes: {from: caret, insert}});
                    const from = tr.changes.mapPos(completion.from, -1), to = tr.changes.mapPos(completion.to, 1);
                    completion = completion.map(completion, tr.changes);
                    view.state = tr.state;
                    if (completion.validFor?.test(view.state.sliceDoc(from, to))) {
                        const option = completion.options[0];
                        option.apply(view, option, from, to);
                        accepted = view.state.doc.toString();
                    }
                }
                console.log(JSON.stringify({name, config, reconfigure, insert, params: initialParams,
                    response, validity, next, accepted}));
            } finally {
                plugin.destroy();
            }
        }
    } finally {
        client.disconnect();
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
