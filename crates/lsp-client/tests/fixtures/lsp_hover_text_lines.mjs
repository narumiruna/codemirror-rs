// node crates/lsp-client/tests/fixtures/lsp_hover_text_lines.mjs <populated-archive-root>
// Use the local SHA-512 pins. For offline replay, expose tar and gzip but not curl on PATH.
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = realpathSync(mkdtempSync(join(tmpdir(), 'lsp-hover-text-lines-')));
try {
    const name = '@codemirror/lsp-client';
    const {load, pins} = pinnedModules(resolve(process.argv[2]), root);
    const {LSPClient, LSPPlugin, hoverTooltips} = await load(name);
    const {EditorState, Text} = await load('@codemirror/state');
    const {activateHover} = await load('@codemirror/view');
    const pin = pins.get(name);
    const uri = 'file:///memory/hover.txt';
    const capabilities = {hoverProvider: true};
    console.log(JSON.stringify({package: `${name}@${pin.version}`, integrity: pin.integrity, uri, capabilities}));

    for (const {name, lines, point, range} of [
        {name: 'content-cr', lines: ['a😀\rb', 'z'], point: 4,
            range: {start: {line: 0, character: 3}, end: {line: 0, character: 5}}},
        // The backing string has CRLF, but only the LF is a line break.
        {name: 'content-cr-before-lf', lines: ['a😀\r', 'z'], point: 4,
            range: {start: {line: 0, character: 4}, end: {line: 1, character: 1}}},
        // Both CR and LF are content in the first line.
        {name: 'content-crlf', lines: ['a😀\r\nb', 'z'], point: 5,
            range: {start: {line: 0, character: 3}, end: {line: 0, character: 6}}},
    ]) {
        const doc = Text.of(lines);
        let receive, didOpen;
        const {promise: requested, resolve: resolveRequest} = Promise.withResolvers();
        const reply = (id, result) => receive(JSON.stringify({jsonrpc: '2.0', id, result}));
        const client = new LSPClient();
        await client.connect({subscribe(fn) { receive = fn; }, unsubscribe() {}, send(raw) {
            const message = JSON.parse(raw);
            if (message.method === 'initialize') queueMicrotask(() => reply(message.id, {capabilities}));
            if (message.method === 'textDocument/didOpen') didOpen = message;
            if (message.method === 'textDocument/hover') resolveRequest(message);
        }}).initializing;

        // Run the real LSP and hover plugins. No tooltip DOM is constructed.
        const tooltip = hoverTooltips();
        const hoverPlugin = tooltip.extension[1];
        const [spec] = client.plugin(uri, 'plaintext')[0];
        const plugins = new Map();
        const view = {
            state: EditorState.create({doc, extensions: tooltip}),
            dom: {addEventListener() {}, removeEventListener() {}},
            plugin(plugin) { return plugins.get(plugin) ?? null; },
            dispatch(spec) { this.state = this.state.update(spec).state; },
        };
        plugins.set(spec.value.plugin, new LSPPlugin(view, spec.value.arg));
        plugins.set(hoverPlugin, hoverPlugin.create(view));
        try {
            activateHover(view, point, 1, {tooltip});
            const request = await requested;
            assert.ok(didOpen);
            const result = {range, contents: {kind: 'plaintext', value: name}};
            reply(request.id, result);
            await new Promise(resolve => setImmediate(resolve));
            const [hover] = view.state.field(tooltip.active);
            assert.ok(hover);
            const bytes = pos => Buffer.byteLength(doc.sliceString(0, pos));
            console.log(JSON.stringify({name, lines, byteOffset: bytes(point), didOpen,
                method: request.method, params: request.params, result,
                hover: {from: bytes(hover.pos), to: bytes(hover.end), above: hover.above}}));
        } finally {
            for (const plugin of plugins.values()) plugin.destroy();
            client.disconnect();
        }
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
