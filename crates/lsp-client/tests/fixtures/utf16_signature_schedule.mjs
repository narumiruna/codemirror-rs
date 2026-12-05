// node crates/lsp-client/tests/fixtures/utf16_signature_schedule.mjs <local pinned archives>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archiveDir = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'lsp-utf16-signature-schedule-'));
const emit = row => console.log(JSON.stringify(row));
const tick = () => new Promise(resolve => setImmediate(resolve));
const signature = 'textDocument/signatureHelp';
const didOpen = 'textDocument/didOpen';
const didChange = 'textDocument/didChange';
const uri = 'file:///memory/signature-scheduling.txt';
const capabilities = {textDocumentSync: 1, signatureHelpProvider: {triggerCharacters: ['('], retriggerCharacters: [',']}};
const seed = {
    signatures: [{label: 'f(\ud800)', documentation: null, parameters: [{label: [2, 3]}]}],
    activeSignature: null,
    activeParameter: 0,
    opaque: {text: '\udc00', value: [false, null]},
};

const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
function packInput(input) {
    if (input && 'reply' in input) return {replyJSON: JSON.stringify(input.reply)};
    if (!input?.update) return input;
    const {changes, selection, userEvent} = input.update;
    return {update: {
        edits: (Array.isArray(changes) ? changes : changes ? [changes] : [])
            .map(({from, to, insert}) => [from, to ?? from, ...insert.split('\n').map(units)]),
        selection: selection?.anchor, userEvent,
    }};
}
function packFrame({method, params}) {
    const {textDocument} = params;
    if (method === signature) return {method, paramsJSON: JSON.stringify(params)};
    return {method, uri: textDocument.uri, version: textDocument.version,
        text: units(method === didOpen ? textDocument.text : params.contentChanges[0].text)};
}

// Only the signature debounce uses 250 ms on this path. RPC timeouts and all
// other delays use the original timers, with their original callback arguments.
function installClock() {
    const {setTimeout: nativeSet, clearTimeout: nativeClear} = globalThis;
    const pending = new Map(), rpc = new Set(), events = [];
    const nativeRpc = {armed: 0, cleared: 0};
    let now = 0;
    globalThis.setTimeout = function(callback, ms, ...args) {
        if (ms !== 250) {
            const handle = nativeSet(callback, ms, ...args);
            if (ms === 3000) {
                nativeRpc.armed++;
                rpc.add(handle);
            }
            return handle;
        }
        const handle = Symbol('virtual 250 ms timer'), due = now + ms;
        events.push(['arm', due]);
        pending.set(handle, {due, run: () => callback(...args)});
        return handle;
    };
    globalThis.clearTimeout = function(handle) {
        if (typeof handle === 'symbol') {
            if (pending.has(handle)) events.push(['cancel', pending.get(handle).due]);
            pending.delete(handle);
            return;
        }
        if (rpc.delete(handle)) nativeRpc.cleared++;
        nativeClear(handle);
    };
    return {
        get now() { return now; },
        deadlines: () => [...pending.values()].map(timer => timer.due),
        events: () => events.splice(0),
        nativeRpc,
        async advance(target) {
            assert(target >= now);
            for (;;) {
                const next = [...pending].sort((a, b) => a[1].due - b[1].due)[0];
                if (!next || next[1].due > target) break;
                const [handle, {due, run}] = next;
                now = due;
                pending.delete(handle);
                events.push(['fire', due]);
                run();
                await tick();
            }
            now = target;
        },
        restore() {
            globalThis.setTimeout = nativeSet;
            globalThis.clearTimeout = nativeClear;
            for (const handle of rpc) nativeClear(handle);
        },
    };
}

async function capture({EditorState, Text, ViewUpdate, showTooltip, LSPClient, LSPPlugin, showSignatureHelp, signatureHelp}, clock) {
    const doc = 'f(😀\narg)';
    const [field, pluginKey] = signatureHelp({keymap: false});
    const reject = 'input.type.rejected', suppress = 'input.type.suppressed';
    const extensions = [field,
        EditorState.transactionFilter.of(tr => tr.isUserEvent(reject) ? [] : tr),
        EditorState.changeFilter.of(tr => !tr.isUserEvent(suppress)),
    ];
    const plugins = new Map(), wire = [];
    const client = new LSPClient();
    let receive, lastRequest;
    const reply = (id, result) => receive(JSON.stringify({jsonrpc: '2.0', id, result}));
    const view = {
        state: EditorState.create({doc: Text.of(doc.split('\n')), selection: {anchor: 2}, extensions}),
        plugin(key) { return plugins.get(key) ?? null; },
        dispatch(spec) { return this.update([this.state.update(spec)]); },
        update(transactions) {
            const state = transactions.at(-1).state;
            const update = ViewUpdate.create(this, state, transactions);
            this.state = state;
            for (const plugin of plugins.values()) plugin.update(update);
            return {docChanged: update.docChanged, selectionSet: update.selectionSet};
        },
    };
    const context = (kind, char, active = true) => ({triggerKind: kind, isRetrigger: active,
        ...(char === undefined ? {} : {triggerCharacter: char}), ...(active ? {activeSignatureHelp: seed} : {})});
    const sent = (ctx, line, character) => ({context: ctx, position: {line, character}, textDocument: {uri}});
    const flush = (version, text) => ({textDocument: {uri, version}, contentChanges: [{text}]});

    async function step(name, at, input, expected) {
        await clock.advance(at);
        let effective;
        if (input?.invoke) assert.equal(showSignatureHelp(view), true, name);
        if (input?.update) effective = view.dispatch(input.update);
        if (input && 'reply' in input) {
            assert.notEqual(lastRequest, undefined, name);
            reply(lastRequest, input.reply);
            lastRequest = undefined;
        }
        await tick();
        const head = view.state.selection.main.head, sig = view.state.field(field);
        const anchor = view.state.facet(showTooltip)[0]?.pos ?? null;
        const timers = clock.events(), due = clock.deadlines();
        const frames = wire.splice(0);
        const expectedFrames = [];
        if (expected.open) expectedFrames.push([didOpen, expected.open]);
        if (expected.flush) expectedFrames.push([didChange, expected.flush]);
        if (expected.request) expectedFrames.push([signature, expected.request]);
        assert.deepEqual(frames.map(({at, message: {method, params}}) => [at, method, params]),
            expectedFrames.map(([method, params]) => [at, method, params]), name);
        for (const {message} of frames) {
            if (message.method === signature) {
                assert.equal(lastRequest, undefined, name);
                lastRequest = message.id;
            }
        }
        assert.deepEqual({head, anchor, due, timers, effective}, {
            head: expected.head, anchor: expected.anchor ?? null, due: expected.due ? [expected.due] : [],
            timers: expected.timers ?? [], effective: expected.effective,
        }, name);
        assert.deepEqual(sig?.data ?? null, anchor === null ? null : seed, name);
        emit({at, name, input: packInput(input), effective, head, anchor, due,
            ...(timers.length ? {timers} : {}), wire: frames.map(frame => packFrame(frame.message))});
    }

    const changed = {docChanged: true, selectionSet: false};
    const selected = {docChanged: false, selectionSet: true};
    const ignored = {docChanged: false, selectionSet: false};
    const choose = anchor => ({update: {selection: {anchor}}});
    const type = (from, insert, anchor, userEvent = 'input.type') => ({update: {changes: {from, insert},
        ...(anchor === undefined ? {} : {selection: {anchor}}), userEvent}});
    const trigger = (char, active = true) => context(2, char, active);
    const invoke = (active = true) => context(1, undefined, active);
    try {
        await client.connect({
            subscribe(fn) { receive = fn; },
            unsubscribe() { receive = undefined; },
            send(raw) {
                const message = JSON.parse(raw);
                if (message.method === 'initialize') queueMicrotask(() => reply(message.id, {capabilities}));
                else if (!['initialized', 'textDocument/didClose'].includes(message.method)) {
                    wire.push({at: clock.now, message});
                }
            },
        }).initializing;
        const [spec] = client.plugin(uri, 'plaintext')[0];
        plugins.set(spec.value.plugin, new LSPPlugin(view, spec.value.arg));
        plugins.set(pluginKey, pluginKey.create(view));
        await step('open', 0, undefined, {head: 2, open: {textDocument: {uri, languageId: 'plaintext', text: doc, version: 0}}});
        await step('seed manual request', 0, {invoke: true}, {head: 2, request: sent(invoke(false), 0, 2)});
        await step('accept raw seed', 0, {reply: seed}, {head: 2, anchor: 2});
        await step('explicit caret arms deadline', 10, choose(3),
            {head: 3, anchor: 2, effective: selected, due: 260, timers: [['arm', 260]]});
        await step('explicit caret replaces deadline', 70, choose(7),
            {head: 7, anchor: 2, effective: selected, due: 320, timers: [['cancel', 260], ['arm', 320]]});
        const docOnly = {update: {changes: [{from: 0, insert: 'Q\n'}, {from: 5, insert: '\udc00X'}]}};
        const mappedDoc = 'Q\nf(😀\n\udc00Xarg)';
        const mapped = {head: 11, anchor: 4, due: 320};
        await step('doc-only edit maps caret and anchor, not deadline', 110, docOnly, {...mapped, effective: changed});
        await step('old deadline is silent', 260, undefined, mapped);
        await step('one ms before new deadline', 319, undefined, mapped);
        await step('content request at replacement deadline', 320, undefined, {head: 11, anchor: 4,
            timers: [['fire', 320]], flush: flush(1, mappedDoc), request: sent(context(3), 2, 4)});
        await step('accept unchanged data', 320, {reply: seed}, {head: 11, anchor: 4});

        await step('explicit same caret still arms', 330, choose(11),
            {head: 11, anchor: 4, effective: selected, due: 580, timers: [['arm', 580]]});
        await step('rejected typed trigger and selection leave deadline', 340, type(10, '(', 12, reject),
            {head: 11, anchor: 4, effective: ignored, due: 580});
        await step('change filter drops trigger but keeps explicit selection', 350, type(10, '(', 10, suppress),
            {head: 10, anchor: 4, effective: selected, due: 600, timers: [['cancel', 580], ['arm', 600]]});
        const triggeredDoc = 'Q\nf(😀\n\udc00Xa,rg)';
        await step('accepted typed retrigger cancels timer immediately', 360, type(10, ',', 11), {head: 11, anchor: 4,
            effective: {docChanged: true, selectionSet: true}, timers: [['cancel', 600]],
            flush: flush(2, triggeredDoc), request: sent(trigger(','), 2, 4)});
        await step('accept triggered reply', 360, {reply: seed}, {head: 11, anchor: 4});
        await step('canceled typed deadline is silent', 600, undefined, {head: 11, anchor: 4});

        await step('arm before manual invocation', 610, choose(12),
            {head: 12, anchor: 4, effective: selected, due: 860, timers: [['arm', 860]]});
        await step('manual invocation cancels timer immediately', 620, {invoke: true},
            {head: 12, anchor: 4, timers: [['cancel', 860]], request: sent(invoke(), 2, 5)});
        await step('null reply clears signature state', 620, {reply: null}, {head: 12});
        await step('canceled manual deadline is silent', 860, undefined, {head: 12});

        await step('inactive explicit selection does not arm', 870, choose(10), {head: 10, effective: selected});
        await step('inactive retrigger-only input is silent', 880, type(13, ','), {head: 10, effective: changed});
        await step('inactive state remains silent past 250 ms', 1130, undefined, {head: 10});
        await step('normal trigger still works while inactive', 1140, type(13, '('), {head: 10, effective: changed,
            flush: flush(3, 'Q\nf(😀\n\udc00Xa,rg(,)'), request: sent(trigger('(', false), 2, 3)});
        await step('close out inactive trigger reply', 1140, {reply: null}, {head: 10});
        assert.equal(lastRequest, undefined);
        assert.deepEqual(clock.nativeRpc, {armed: 6, cleared: 6});
        emit({check: 'native timers passed through', rpcTimeoutMs: 3000, ...clock.nativeRpc});
    } finally {
        for (const plugin of [...plugins.values()].reverse()) plugin.destroy();
        await tick();
        client.disconnect();
    }
}

let clock;
try {
    const {pins, installed, load} = pinnedModules(archiveDir, scratch, {offline: true});
    const pin = pins.get('@codemirror/lsp-client');
    assert.equal(pin.version, '6.3.1');
    const lsp = await load(pin.name);
    const state = await load('@codemirror/state');
    const view = await load('@codemirror/view');
    clock = installClock();
    assert.equal(await new Promise(resolve => setTimeout(resolve, 0, 'native 0 ms')), 'native 0 ms');
    emit({package: `${pin.name}@${pin.version}`, integrity: pin.integrity, verifiedArchives: installed.size,
        clock: {virtualTimeoutMs: 250, otherTimeouts: 'native'}, capabilities});
    await capture({...lsp, ...state, ...view}, clock);
} finally {
    clock?.restore();
    rmSync(scratch, {recursive: true, force: true});
}
