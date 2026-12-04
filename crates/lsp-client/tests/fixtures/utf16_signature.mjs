// node crates/lsp-client/tests/fixtures/utf16_signature.mjs <local pinned archives>
// In-memory peer and state/view adapter. No browser, server process, or network.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'lsp-utf16-signature-'));
const uri = 'file:///memory/signature.txt';
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
const emit = row => console.log(JSON.stringify(row));
const tick = () => new Promise(resolve => setImmediate(resolve));
const packDoc = doc => typeof doc === 'string' ? {string: units(doc)} : {kind: doc.kind, value: units(doc.value)};
const packHelp = help => help == null ? null : ({...help, signatures: help.signatures.map(sig => ({
    ...sig, label: units(sig.label), documentation: sig.documentation == null ? undefined : packDoc(sig.documentation),
    parameters: sig.parameters?.map(param => ({label: Array.isArray(param.label) ? {span: param.label} : {string: units(param.label)},
        documentation: param.documentation == null ? undefined : packDoc(param.documentation)})),
}))});

// Capture the exact text-node splits made by the stock tooltip. Do not parse
// HTML or execute markup. The documentation hook records its input unchanged.
class Element {
    children = [];
    classList = {add() {}};
    text = '';
    appendChild(child) { this.children.push(child); return child; }
    set textContent(text) { this.text = text; }
    get textContent() { return this.text + this.children.map(child => child.textContent).join(''); }
}

try {
    const {pins, load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const pin = pins.get('@codemirror/lsp-client');
    assert.equal(pin.version, '6.3.1');
    const {LSPClient, LSPPlugin, showSignatureHelp, signatureHelp, nextSignature, prevSignature} = await load(pin.name);
    const {EditorState, Text} = await load('@codemirror/state');
    const {ViewUpdate, showTooltip} = await load('@codemirror/view');
    globalThis.document = {createElement: () => new Element(), createTextNode: textContent => ({textContent})};
    emit({package: `${pin.name}@${pin.version}`, integrity: pin.integrity, uri});

    async function scenario(name, lines, caret, run) {
        const triggerCharacters = ['(', '\ud83d', ','];
        const retriggerCharacters = ['\udc00', '||'];
        const capabilities = {textDocumentSync: 1, signatureHelpProvider: {triggerCharacters, retriggerCharacters}};
        const wire = [], requests = new Map();
        let receive, onRequest;
        const reply = (id, result) => receive(JSON.stringify({jsonrpc: '2.0', id, result}));
        const client = new LSPClient();
        await client.connect({subscribe(fn) { receive = fn; }, unsubscribe() {}, send(raw) {
            const msg = JSON.parse(raw);
            if (msg.method === 'initialize') queueMicrotask(() => reply(msg.id, {capabilities}));
            if (msg.method === 'textDocument/didOpen' || msg.method === 'textDocument/didChange') wire.push(msg);
            if (msg.method === 'textDocument/signatureHelp') {
                wire.push(msg);
                onRequest?.();
            }
        }}).initializing;
        const [field, signaturePlugin] = signatureHelp({keymap: false});
        const [spec] = client.plugin(uri, 'plaintext')[0];
        const plugins = new Map();
        const view = {
            state: EditorState.create({doc: Text.of(lines), selection: {anchor: caret}, extensions: [field]}),
            plugin(key) { return plugins.get(key) ?? null; },
            dispatch(spec) { this.update([this.state.update(spec)]); },
            update(transactions) {
                const state = transactions.at(-1).state;
                const update = ViewUpdate.create(this, state, transactions);
                this.state = state;
                for (const plugin of plugins.values()) plugin.update(update);
            },
        };
        const lsp = new LSPPlugin(view, spec.value.arg);
        plugins.set(spec.value.plugin, lsp);
        plugins.set(signaturePlugin, signaturePlugin.create(view));
        const tooltip = () => view.state.facet(showTooltip)[0];
        const plan = () => {
            const shown = tooltip();
            if (!shown) return null;
            let documentation = null;
            lsp.docToHTML = doc => { documentation = packDoc(doc); return ''; };
            const {dom} = shown.create(view);
            const signature = dom.children.find(child => child.className === 'cm-lsp-signature');
            const number = dom.children.find(child => child.className === 'cm-lsp-signature-num')?.textContent;
            const [active, count] = number ? number.split('/').map(Number) : [1, 1];
            const highlight = signature.children[1];
            const start = signature.children[0]?.textContent.length;
            assert.equal(dom.children.some(child => child.className?.startsWith('cm-lsp-signature-documentation')), documentation !== null);
            return {anchor: shown.pos, above: shown.above, active: active - 1, count, label: units(signature.textContent),
                highlight: highlight ? [start, start + highlight.textContent.length] : null,
                highlightedText: highlight ? units(highlight.textContent) : null, documentation};
        };
        const takeEvents = () => wire.splice(0).map(({method, params}) => ({method, params: {
            ...params, ...(params.contentChanges ? {contentChanges: params.contentChanges.map(({text}) => ({text: units(text)}))} : {}),
        }}));
        try {
            await tick();
            const [open] = takeEvents();
            assert.equal(open.method, 'textDocument/didOpen');
            emit({scenario: name, lines: lines.map(units), caret, triggerCharacters: triggerCharacters.map(units),
                retriggerCharacters: retriggerCharacters.map(units), openText: units(open.params.textDocument.text)});
            await run(async (name, action) => {
                const {invoke, update, request, respond, result, cycle, sync, stale} = action;
                let packedUpdate, expectedEffect;
                const ready = request && Promise.withResolvers();
                onRequest = ready?.resolve;
                if (invoke) assert.equal(showSignatureHelp(view), true);
                if (update) {
                    let state = view.state;
                    const steps = update.map(({edits = [], selection, type}) => {
                        const tr = state.update({changes: edits.map(([from, to, ...lines]) => ({from, to, insert: Text.of(lines)})),
                            selection: selection == null ? undefined : {anchor: selection}, userEvent: type ? 'input.type' : undefined});
                        state = tr.state;
                        return tr;
                    });
                    view.update(steps);
                    packedUpdate = update.map(({edits, ...step}) => ({...step, edits: edits?.map(([from, to, ...lines]) => [from, to, ...lines.map(units)])}));
                }
                if (cycle) assert.equal((cycle === 'next' ? nextSignature : prevSignature)(view), true);
                if (sync) client.sync();
                if (request) await ready.promise;
                else await tick();
                if (respond) {
                    const before = tooltip();
                    assert.ok(requests.has(respond), respond);
                    reply(requests.get(respond), result);
                    await tick();
                    expectedEffect = tooltip() === before ? 'keep' : tooltip() ? 'show' : 'clear';
                    if (stale) assert.equal(expectedEffect, 'keep');
                    requests.delete(respond);
                }
                const index = wire.findIndex(msg => msg.method === 'textDocument/signatureHelp');
                let sent;
                if (request) {
                    assert.equal(index, wire.length - 1, 'flush before request');
                    const [{id, method, params}] = wire.splice(index, 1);
                    requests.set(request, id);
                    const context = {...params.context};
                    if (context.triggerCharacter != null) context.triggerCharacter = units(context.triggerCharacter);
                    if (context.activeSignatureHelp != null) context.activeSignatureHelp = packHelp(context.activeSignatureHelp);
                    sent = {method, params: {...params, context}, paramsJSON: JSON.stringify(params),
                        sourceOffset: view.state.selection.main.head,
                        version: client.workspace.getFile(uri).version};
                } else {
                    assert.equal(index, -1, `unexpected request: ${name}`);
                }
                emit({name, ...action, update: packedUpdate, result: respond ? packHelp(result) : undefined,
                    resultJSON: respond ? JSON.stringify(result) : undefined,
                    expectedEffect, sent, events: takeEvents(), plan: plan()});
            });
            assert.equal(requests.size, 0);
        } finally {
            for (const plugin of plugins.values()) plugin.destroy();
            client.disconnect();
        }
    }

    const seed = {signatures: [
        {label: 'f(😀😀, \ud800)', parameters: [
            {label: [3, 4], documentation: {kind: 'markdown', value: '**\ud800**'}}, {label: '\ud83d'}, {label: 'not found'},
        ], documentation: '\ud800\0\udc00\r\n<&', activeParameter: 0},
        {label: 'f(x, x)', parameters: [{label: 'x'}, {label: [5, 5]}], documentation: {kind: 'markdown', value: '*\udc00*'}},
        {label: 'f(y)', parameters: [{label: ''}], documentation: {kind: 'plaintext', value: ''}},
        {label: 'f(z)', parameters: [{label: [2, 3]}], documentation: '', activeParameter: 9},
    ], activeParameter: 0};
    const seedUpdate = (n, fields, activeSignature) => ({...seed, activeSignature,
        signatures: seed.signatures.map((sig, i) => i === n ? {...sig, ...fields} : sig)});
    await scenario('lossless requests and display', ['a😀\ud800\r\nZ', 'x\ry', ''], 2, async step => {
        await step('invoke inside pair', {invoke: true, request: 'seed'});
        await step('tuple inside pair and raw docs', {respond: 'seed', result: seed});
        await step('first overload does not wrap', {cycle: 'prev'});
        await step('repeated string chooses first', {cycle: 'next'});
        await step('empty parameter at zero has no painted span', {cycle: 'next'});
        await step('out-of-range parameter and empty raw docs', {cycle: 'next'});
        await step('last overload does not wrap', {cycle: 'next'});
        await step('previous overload', {cycle: 'prev'});
        await step('previous overload again', {cycle: 'prev'});
        await step('selection debounce from second stored line', {update: [{selection: 9}], request: 'content'});
        await step('content change keeps overload and updates parameter', {respond: 'content',
            result: seedUpdate(1, {activeParameter: 1, documentation: {kind: 'plaintext', value: '\ud800\ud800'}}, 0)});
        await step('invocation from same caret', {invoke: true, request: 'same'});
        await step('same chosen parameter keeps shown overload and old data', {respond: 'same',
            result: seedUpdate(0, {documentation: 'ignored'}, 0)});
        await step('two fragments and retriggers', {update: [{type: true, edits: [[0, 0, '\ud83d,'], [5, 5, '||\udc00']]}], request: 'typed'});
        await step('first code unit substring and same-label anchor', {respond: 'typed', result: seedUpdate(0, {activeParameter: 1}, 0)});
        await step('invoke for missing string', {invoke: true, request: 'missing'});
        await step('missing substring has no highlight', {respond: 'missing', result: seedUpdate(0, {activeParameter: 2}, 0)});
        await step('select content LF, not a stored break', {update: [{selection: 10}], request: 'lf'});
        await step('null clears current tooltip', {respond: 'lf', result: null});
        await step('EOF with trailing stored break', {update: [{selection: 17}]});
        await step('invoke at EOF', {invoke: true, request: 'empty'});
        await step('empty signatures without a tooltip', {respond: 'empty', result: {signatures: []}});
        await step('match isolated trigger within paired input', {update: [{type: true, edits: [[0, 0, '\udc00😀']]}], request: 'high'});
        await step('no implicit active parameter zero', {respond: 'high', result: {signatures: [{label: '?\ud800', parameters: [{label: [1, 2]}]}]}});
        await step('invoke to compare isolated units', {invoke: true, request: 'changed'});
        await step('nonidentical label units show new data', {respond: 'changed', result: {signatures: [{label: '?\udc00'}]}});
        await step('last matching fragment beats earlier configured priority', {
            update: [{type: true, edits: [[0, 0, '||'], [2, 2, '\udc00'], [5, 5, 'no match']]}], request: 'last',
        });
        await step('empty signatures clear an open tooltip', {respond: 'last', result: {signatures: []}});
    });

    await scenario('accepted anchor mapping and invalidations', ['a😀bc'], 1, async step => {
        await step('seed at start of pair', {invoke: true, request: 'seed'});
        await step('show seed before batch', {respond: 'seed', result: {signatures: [{label: 'old()'}]}});
        await step('request with same caret before batch', {invoke: true, request: 'batch'});
        await step('map shown per step, pending through composed edit', {update: [{edits: [[0, 0, '\ud800X']]}, {edits: [[1, 5, '']]}]});
        await step('synchronize between request and reply', {sync: true});
        await step('reply uses the composed anchor', {respond: 'batch', result: {signatures: [{label: 'new()'}]}});
        await step('keep shown anchor before insertion at its position', {update: [{edits: [[0, 0, '😀']]}]});
        await step('invoke then reset selection', {invoke: true, request: 'reset'});
        await step('explicitly set unchanged caret', {update: [{selection: 3}]});
        await step('reset rejects empty reply', {respond: 'reset', result: null, stale: true});
        await step('request before supersession', {invoke: true, request: 'old'});
        await step('supersede at same caret', {invoke: true, request: 'new'});
        await step('newest reply wins', {respond: 'new', result: {signatures: [{label: 'newest()'}]}});
        await step('older reply is ignored', {respond: 'old', result: {signatures: [{label: 'older()'}]}, stale: true});
    });

    await scenario('pending edits at a split pair', ['a😀bc'], 2, async step => {
        await step('request at the split', {invoke: true, request: 'split'});
        await step('insert before and at the pending anchor', {update: [{edits: [[0, 0, '\ud800'], [2, 2, '\udc00']]}]});
        await step('show mapped anchor without a sync', {respond: 'split', result: {signatures: [{label: 'split()'}]}});
        await step('replace across the shown anchor', {update: [{edits: [[2, 5, '\ud800']]}]});
    });
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
