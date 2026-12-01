// node crates/parity-tests/tests/fixtures/lsp_signature_anchor.mjs <populated-archive-root>
// Use the local SHA-512 pins. For offline replay, expose tar and gzip but not curl on PATH.
// This replay has no DOM, file navigation, or server process.
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = realpathSync(mkdtempSync(join(tmpdir(), 'lsp-signature-anchor-')));
try {
    const name = '@codemirror/lsp-client';
    const {load, pins} = pinnedModules(resolve(process.argv[2]), root);
    const {LSPClient, LSPPlugin, showSignatureHelp, signatureHelp} = await load(name);
    const {EditorState} = await load('@codemirror/state');
    const {ViewUpdate, showTooltip} = await load('@codemirror/view');
    const pin = pins.get(name);
    const uri = 'file:///memory/example';
    const result = {signatures: [{label: 'call(first, second)'}]};
    const tick = () => new Promise(resolve => setImmediate(resolve));
    const bytes = text => Buffer.byteLength(text);
    const scenarios = [
        // Neither deletion covers the anchor in its own transaction.
        {name: 'adjacent', source: 'call(é😀  x)', caret: 8,
            changes: [[6, 8, ''], [6, 7, '']], finalDoc: 'call(é x)'},
        // The second edit deletes the anchor and part of the first insertion.
        // A single composed edit starts before the part of 'éX' that survives.
        {name: 'covering', source: 'a😀bc', caret: 1,
            changes: [[0, 0, 'éX'], [1, 5, '']], finalDoc: 'ébc'},
    ];

    async function run({name, source, caret, changes, finalDoc}, batched, replyAfter) {
        let receive, request, didChange;
        const client = new LSPClient();
        const reply = (id, result) => receive(JSON.stringify({jsonrpc: '2.0', id, result}));
        await client.connect({subscribe(fn) { receive = fn; }, unsubscribe() {}, send(raw) {
            const message = JSON.parse(raw);
            if (message.method === 'initialize') {
                queueMicrotask(() => reply(message.id, {capabilities: {
                    textDocumentSync: 2, signatureHelpProvider: {},
                }}));
            } else if (message.method === 'textDocument/signatureHelp') {
                request = message;
            } else if (message.method === 'textDocument/didChange') {
                assert.equal(didChange, undefined);
                didChange = message;
            }
        }}).initializing;

        // Run the real state field and view plugins. The view adapter only
        // accepts transactions and reports updates; it never creates a tooltip DOM.
        const [field, signaturePlugin] = signatureHelp({keymap: false});
        const [spec] = client.plugin(uri, 'plaintext')[0];
        const plugins = new Map();
        const view = {
            state: EditorState.create({doc: source, selection: {anchor: caret}, extensions: [field]}),
            plugin(plugin) { return plugins.get(plugin) ?? null; },
            dispatch(spec) {
                this.update([this.state.update(spec)]);
            },
            update(transactions) {
                const state = transactions.at(-1).state;
                const update = ViewUpdate.create(this, state, transactions);
                this.state = state;
                for (const plugin of plugins.values()) plugin.update(update);
            },
        };
        plugins.set(spec.value.plugin, new LSPPlugin(view, spec.value.arg));
        plugins.set(signaturePlugin, signaturePlugin.create(view));
        const anchor = () => {
            const [tooltip] = view.state.facet(showTooltip);
            return tooltip ? bytes(view.state.sliceDoc(0, tooltip.pos)) : null;
        };
        const requestByte = bytes(view.state.sliceDoc(0, view.state.selection.main.head));
        assert.equal(showSignatureHelp(view), true);
        await tick();
        assert.ok(request);
        const respond = async () => { reply(request.id, result); await tick(); };
        const edits = [], anchors = [];
        if (replyAfter === 0) await respond();
        anchors.push(anchor());
        let state = view.state;
        const transactions = [];
        for (const [from, to, insert] of changes) {
            edits.push([bytes(state.sliceDoc(0, from)), bytes(state.sliceDoc(0, to)), insert]);
            const transaction = state.update({changes: {from, to, insert}});
            state = transaction.state;
            if (batched) {
                transactions.push(transaction);
            } else {
                view.update([transaction]);
                anchors.push(anchor());
            }
        }
        if (batched) {
            view.update(transactions);
            anchors.push(anchor());
        }
        if (replyAfter === 2) await respond();
        anchors.push(anchor());
        assert.equal(anchors.at(-1), name === 'adjacent' ? bytes('call(é') :
            batched && replyAfter === 2 ? 0 : bytes('é'));
        client.sync();
        await tick();
        assert.deepEqual(didChange.params.contentChanges, [{text: finalDoc}]);
        for (const plugin of plugins.values()) plugin.destroy();
        client.disconnect();
        return {name, source, batched, replyAfter, requestByte, params: request.params,
            edits, anchors, didChange};
    }

    const steps = [];
    for (const scenario of scenarios)
        for (const [batched, replyAfter] of [[false, 0], [false, 2], [true, 0], [true, 2]])
            steps.push(await run(scenario, batched, replyAfter));
    console.log(JSON.stringify({package: `${name}@${pin.version}`, integrity: pin.integrity,
        uri, result, steps}));
} finally {
    rmSync(root, {recursive: true, force: true});
}
