// node crates/lsp-client/tests/fixtures/utf16_hover_timing.mjs <offline archive root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local archives');
const scratch = mkdtempSync(join(tmpdir(), 'lsp-utf16-hover-timing-replay-'));
const uri = 'file:///memory/hover-timing.txt';
const capabilities = {hoverProvider: true, textDocumentSync: 2};
const initialLines = ['a😀\ud800z', 'b\udc00c'];
const hoverTime = 12;
const didOpen = 'textDocument/didOpen', didChange = 'textDocument/didChange', hover = 'textDocument/hover';
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
const emit = row => console.log(JSON.stringify(row));
const settle = () => new Promise(done => setImmediate(done));

function installClock() {
    const {now: nativeNow} = Date;
    const {setTimeout: nativeSet, clearTimeout: nativeClear} = globalThis;
    const timers = new Map(), events = [];
    const rpc = {armed: 0, cleared: 0};
    let now = 0, id = 0;
    Date.now = () => now;
    globalThis.setTimeout = (run, ms, ...args) => {
        assert([hoverTime, 20, 3000].includes(ms), `unexpected timeout: ${ms}`);
        const due = now + ms;
        timers.set(++id, {due, ms, run: () => run(...args)});
        if (ms === 3000) rpc.armed++;
        else events.push(['arm', due]);
        return id;
    };
    globalThis.clearTimeout = token => {
        const timer = timers.get(token);
        if (!timer) return;
        timers.delete(token);
        if (timer.ms === 3000) rpc.cleared++;
        else events.push(['cancel', timer.due]);
    };
    return {
        get now() { return now; },
        events: () => events.splice(0),
        deadlines: () => [...timers.values()].filter(t => t.ms !== 3000).map(t => t.due),
        rpc,
        async advance(target) {
            assert(target >= now);
            for (;;) {
                const next = [...timers].sort((a, b) => a[1].due - b[1].due)[0];
                if (!next || next[1].due > target) break;
                const [token, {due, ms, run}] = next;
                assert.notEqual(ms, 3000, 'RPC timed out');
                timers.delete(token);
                now = due;
                events.push(['fire', due]);
                run();
                await settle();
            }
            now = target;
        },
        restore() {
            Date.now = nativeNow;
            globalThis.setTimeout = nativeSet;
            globalThis.clearTimeout = nativeClear;
        },
    };
}

function eventTarget() {
    const listeners = new Map();
    return {
        addEventListener(type, handler) {
            assert(!listeners.has(type), `unexpected second ${type} listener`);
            listeners.set(type, handler);
        },
        removeEventListener(type, handler) {
            assert.equal(listeners.get(type), handler);
            listeners.delete(type);
        },
        emit(type, event) { listeners.get(type)(event); },
    };
}

async function capture({EditorState, Text, EditorView, ViewUpdate, showTooltip, LSPClient, LSPPlugin, hoverTooltips}, clock) {
    const client = new LSPClient({highlightLanguage() { assert.fail('no rendering'); }});
    const extension = client.plugin(uri, 'plaintext');
    const [{value: {plugin: lspKey, arg: lspArg}}] = extension[0];
    const tooltips = hoverTooltips({hoverTime});
    const hoverKey = tooltips.extension[1];
    const plugins = new Map(), wire = [], hits = [], published = [], unreturned = new Set();
    const tile = {}, dom = eventTarget();
    let receive, hit, initialized = false, closing = false;
    const record = message => wire.push({at: clock.now, ...message});
    const anchors = tips => tips.map(({pos, end, above}) => [pos, end ?? null, above]);
    const rect = (left, right) => ({left, right, top: 0, bottom: 10});
    const view = {
        state: EditorState.create({doc: Text.of(initialLines), extensions: [extension, tooltips,
            EditorView.exceptionSink.of(error => { throw error; })]}),
        dom, defaultCharacterWidth: 8,
        docView: {tile: {nearest: target => target === tile ? {isWidget: () => false} : null}},
        posAtCoords() { hits.push(hit); return hit; },
        coordsAtPos() { return rect(1, 2); },
        coordsForChar() { return rect(0, 1); },
        bidiSpans() { return []; },
        plugin(key) { return plugins.get(key) ?? null; },
        dispatch(spec) {
            const before = anchors(this.state.field(tooltips.active));
            const tr = this.state.update(spec);
            const update = ViewUpdate.create(this, tr.state, [tr]);
            this.state = update.state;
            for (const plugin of plugins.values()) plugin.update(update);
            const after = anchors(this.state.field(tooltips.active));
            if (JSON.stringify(before) !== JSON.stringify(after)) published.push(after);
            return {docChanged: update.docChanged, selectionSet: update.selectionSet};
        },
    };
    const request = (id, line, character) => ({method: hover, id,
        params: {position: {line, character}, textDocument: {uri}}});
    const open = text => ({method: didOpen, params: {textDocument: {uri, languageId: 'plaintext', version: 0, text}}});
    const change = (version, text) => ({method: didChange, params: {textDocument: {uri, version}, contentChanges: [{text}]}});
    const packFrame = ({method, id, params}) => {
        if (method === hover) return {method, id, params};
        if (method === didOpen) {
            const {text, ...rest} = params.textDocument;
            return {method, params: {textDocument: {...rest, units: units(text)}}};
        }
        assert.equal(method, didChange);
        return {method, params: {...params, contentChanges: params.contentChanges.map(({text, ...rest}) => ({...rest, units: units(text)}))}};
    };
    async function step(action, at, input = {}, expected = {}) {
        await clock.advance(at);
        let effective, data = input;
        if (action === 'move' || action === 'hit') {
            hit = input.hit;
            if (action === 'move') dom.emit('mousemove', {clientX: 0, clientY: 5, target: tile});
        } else if (action === 'edit') {
            const {from, to, insert} = input;
            effective = view.dispatch({changes: {from, to, insert}});
            data = {from, to, insertUnits: units(insert)};
        } else if (action === 'selection') {
            effective = view.dispatch({selection: {anchor: input.anchor}});
        } else if (action === 'reply') {
            const {id, result} = input;
            assert(unreturned.delete(id), `reply to missing request ${id}`);
            const replyJSON = JSON.stringify(result);
            receive(`{"jsonrpc":"2.0","id":${id},"result":${replyJSON}}`);
            data = {id, replyJSON};
        }
        await settle();
        const due = clock.deadlines(), timers = clock.events();
        const frames = wire.splice(0), hitReads = hits.splice(0);
        const active = anchors(view.state.field(tooltips.active));
        const host = anchors(view.state.facet(showTooltip).filter(Boolean));
        const changes = published.splice(0);
        const version = client.workspace.getFile(uri).version;
        const dirty = !view.plugin(lspKey).unsyncedChanges.empty;
        assert.deepEqual(frames, (expected.wire ?? []).map(frame => ({at, ...frame})), `${action}@${at}: wire`);
        assert.deepEqual({due, timers, hitReads, effective, active, host, changes, version, dirty}, {
            due: expected.due ?? [], timers: expected.timers ?? [], hitReads: expected.hitReads ?? [],
            effective: expected.effective, active: expected.active ?? [], host: expected.active ?? [],
            changes: expected.published ?? [], version: expected.version ?? 1, dirty: expected.dirty ?? false,
        }, `${action}@${at}: view and clock`);
        emit({action, at, ...data, effective, ...(hitReads.length ? {hitReads} : {}),
            ...(timers.length ? {timers} : {}), due, wire: frames.map(packFrame), version, dirty, active,
            ...(changes.length ? {published: changes} : {})});
    }
    const edited = {docChanged: true, selectionSet: false};
    const selected = {docChanged: false, selectionSet: true};
    const ranged = [[4, 10, true]], point = [[5, 5, true]];
    const span = {start: {line: 0, character: 4}, end: {line: 1, character: 2}};
    const v1 = 'Q\udc00a😀\ud800z\nb\udc00c', v2 = v1 + '\ud801', v3 = v2 + '\udc01!';
    try {
        await client.connect({
            subscribe(fn) { assert.equal(receive, undefined); receive = fn; },
            unsubscribe(fn) { assert.equal(receive, fn); receive = undefined; },
            send(raw) {
                const {jsonrpc, method, id, params} = JSON.parse(raw);
                assert.equal(jsonrpc, '2.0');
                if (method === 'initialize') {
                    assert.equal(initialized, false);
                    assert.equal(id, 1);
                    assert.equal(params.clientInfo.name, '@codemirror/lsp-client');
                    queueMicrotask(() => receive(JSON.stringify({jsonrpc, id, result: {capabilities}})));
                } else if (method === 'initialized') {
                    assert.equal(initialized, false);
                    assert.deepEqual(params, {});
                    initialized = true;
                } else if (closing) {
                    assert.deepEqual({method, params}, {method: 'textDocument/didClose', params: {textDocument: {uri}}});
                } else {
                    assert(initialized);
                    if (method === hover) {
                        unreturned.add(id);
                        record({method, id, params});
                    } else record({method, params});
                }
            },
        }).initializing;
        assert(initialized);
        const lsp = lspKey.create(view, lspArg);
        assert(lsp instanceof LSPPlugin);
        plugins.set(lspKey, lsp);
        const plugin = hoverKey.create(view);
        assert.equal(plugin.constructor.name, 'HoverPlugin');
        assert.equal(plugin.hoverTime, hoverTime);
        plugins.set(hoverKey, plugin);

        await step('open', 0, {}, {wire: [open('a😀\ud800z\nb\udc00c')], version: 0});
        await step('move', 0, {hit: 4}, {due: [12], timers: [['arm', 12]], version: 0});
        await step('edit', 5, {from: 0, to: 0, insert: 'Q\udc00'}, {due: [12], dirty: true, version: 0, effective: edited});
        await step('advance', 11, {}, {due: [12], dirty: true, version: 0});
        assert.deepEqual([view.state.doc.sliceString(3, 4), view.state.doc.sliceString(4, 5)], ['\ud83d', '\ude00']);
        await step('advance', 12, {}, {wire: [change(1, v1), request(2, 0, 4)], hitReads: [4], timers: [['fire', 12]]});
        await step('selection', 15, {anchor: 7}, {due: [35], timers: [['arm', 35]], effective: selected});
        await step('hit', 34, {hit: 9}, {due: [35]});
        await step('advance', 35, {}, {wire: [request(3, 1, 1)], hitReads: [9], timers: [['fire', 35]]});
        await step('reply', 36, {id: 2, result: {contents: {kind: 'plaintext', value: 'old \ud800 / \udc00'}}});
        await step('reply', 37, {id: 3, result: {range: span, contents: {kind: 'plaintext', value: '\ud801\r\n😀\0\udc01'}}},
            {active: ranged, published: [ranged]});
        await step('selection', 38, {anchor: 1}, {active: ranged, effective: selected});
        await step('edit', 39, {from: 11, to: 11, insert: '\ud801'}, {dirty: true, effective: edited, published: [[]]});
        await step('move', 40, {hit: 5}, {due: [52], timers: [['arm', 52]], dirty: true});
        await step('advance', 52, {}, {wire: [change(2, v2), request(4, 0, 5)], hitReads: [5], timers: [['fire', 52]], version: 2});
        await step('reply', 53, {id: 4, result: {contents: {kind: 'markdown', value: '**\udc02**\n\ud802'}}},
            {active: point, published: [point], version: 2});
        await step('edit', 54, {from: 12, to: 12, insert: '\udc01!'}, {dirty: true, effective: edited, published: [[]], version: 2});
        await step('move', 55, {hit: 10}, {due: [67], timers: [['arm', 67]], dirty: true, version: 2});
        await step('advance', 67, {}, {wire: [change(3, v3), request(5, 1, 2)], hitReads: [10], timers: [['fire', 67]], version: 3});
        await step('reply', 68, {id: 5, result: null}, {version: 3});
        assert.equal(unreturned.size, 0);
        assert.deepEqual(clock.rpc, {armed: 5, cleared: 5});
    } finally {
        closing = true;
        for (const plugin of [...plugins.values()].reverse()) plugin.destroy();
        await settle();
        client.disconnect();
    }
}

let clock;
try {
    const {pins, installed, load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const names = ['@codemirror/lsp-client', '@codemirror/view', '@codemirror/state'];
    assert.equal(pins.get(names[0]).version, '6.3.1');
    assert.equal(pins.get(names[1]).version, '6.44.0');
    const [lsp, view, state] = await Promise.all(names.map(load));
    assert.equal(typeof globalThis.document, 'undefined', 'no DOM renderer');
    const archives = [...installed.keys()].sort().map(name => {
        const {version, integrity} = pins.get(name);
        return {package: `${name}@${version}`, integrity};
    });
    emit({action: 'config', at: 0, archives: archives.filter(archive => names.some(name => archive.package.startsWith(`${name}@`))),
        verifiedArchives: archives.length, uri, capabilities, hoverTime, lines: initialLines.map(units)});
    clock = installClock();
    await capture({...lsp, ...view, ...state}, clock);
    console.error(`Verified ${archives.length} pinned offline archives; completed virtual 68 ms, including ${clock.rpc.cleared} RPC replies.`);
} finally {
    clock?.restore();
    rmSync(scratch, {recursive: true, force: true});
}
