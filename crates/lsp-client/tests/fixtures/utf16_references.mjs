// Replay with crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs.
// Load the pinned npm archives locally. No language server process is used.
import {LSPClient, findReferences} from '@codemirror/lsp-client';
import {EditorState, Text} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const assert = (value, message) => { if (!value) throw new Error(message); };
const tick = () => new Promise(resolve => setTimeout(resolve, 0));
const text = lines => Text.of(lines.map(units => String.fromCharCode(...units)));
const units = str => Array.from({length: str.length}, (_, i) => str.charCodeAt(i));
const capabilities = {referencesProvider: true, textDocumentSync: {openClose: true, change: 2}};
const method = 'textDocument/references';
const source = 'file:///root/pkg/source.rs', target = 'file:///root/pkg/sub/😀.rs';
const unused = 'file:///unrelated/unused.txt', unknown = 'https://example.invalid/unopened';
const loc = (uri, line, character, endLine, endCharacter) => ({uri, range: {
    start: {line, character}, end: {line: endLine, character: endCharacter},
}});
const open = (uri, lines) => ({uri, lines});
const edit = (uri, from, lines, to = from) => ({uri, from, to, lines});
const missing = loc(unknown, 0, 0, 0, 1);
const short = loc(target, 0, 2, 0, 4);
const pair = [0xd83d, 0xde00];
const opener = open(source, [[65, ...pair, 0xd800, 13, 10, 66], [0xdc00, 67]]);
const rows = [{package: '@codemirror/lsp-client@6.3.1',
    integrity: 'sha512-8uCLbozDGJKxEHKkPy3np4dNOvN1sLkRogsFkqm9QSK5nWwPktiqIeh+c9PWD1P3PUwnCgwfS1YWWNuuyts/dw==',
    browser: navigator.userAgent.match(/(?:HeadlessChrome|Chrome)\/([\d.]+)/)?.[1], capabilities}];

for (const scenario of [
    {name: 'stored units, two syncs, pending endpoints and both split limits', head: 2,
        opens: [opener, open(target, [[81, 13, 10, ...pair, 0xdc00, 90],
            [...pair, ...Array(49).fill(97), 0xd800, 77, 0xdc00],
            [0xd800, 102, 111, 111, 0xdc00, ...Array(94).fill(98), ...pair, 121, 122],
            [0xdc00, 84]]), open(unused, [[42]])],
        prepare: [edit(source, 10, [[0xdbc0]])],
        syncs: [[edit(source, 0, [[83]]), edit(target, 0, [[112, 13], []])],
            [edit(target, 0, [[0xdfff]])]],
        pending: [edit(target, 8, [[0xdbff]]), edit(target, 6, [[0xdc17]])],
        result: [short, missing, short, loc(target, 1, 51, 1, 53),
            loc(source, 0, 2, 0, 6), loc(target, 2, 0, 2, 4), loc(target, 2, 99, 3, 1)]},
    {name: 'closed target does not supply rows or affect the header', head: 7,
        opens: [opener, open(unused, [[42]])], prepare: [], syncs: [], pending: [], close: [unused],
        result: [loc(unused, 0, 0, 0, 1), loc(source, 0, 0, 0, 1)]},
    {name: 'point straddles an inserted stored break', head: 4,
        opens: [open(source, [units('ABCDfghij')])], prepare: [], syncs: [],
        pending: [edit(source, 4, [units('!'), units('XY')])],
        result: [loc(source, 0, 4, 0, 4)]},
    ...[['null', null], ['empty', []], ['unopened only', [missing]]].map(([name, result]) =>
        ({name, head: 9, opens: [opener], prepare: [], syncs: [], pending: [], result})),
]) {
    let receive;
    const wire = [], jumps = [];
    const reply = (id, result) => receive(JSON.stringify({jsonrpc: '2.0', id, result}));
    const client = new LSPClient();
    await client.connect({subscribe(fn) { receive = fn; }, unsubscribe() {}, send(raw) {
        const message = JSON.parse(raw);
        if (message.method === 'initialize') queueMicrotask(() => reply(message.id, {capabilities}));
        else if (message.method.startsWith('textDocument/')) wire.push(message);
    }}).initializing;
    const views = new Map(scenario.opens.map(({uri, lines}) => [uri, new EditorView({
        parent: document.body, state: EditorState.create({doc: text(lines),
            selection: {anchor: 0, head: uri === source ? scenario.head : 0},
            extensions: [client.plugin(uri, 'plaintext'), EditorView.updateListener.of(update => {
                if (update.selectionSet) {
                    const {anchor, head} = update.state.selection.main;
                    jumps.push({uri, selection: [anchor, head], scroll: update.transactions[0].scrollIntoView});
                }
            })]}),
    })]));
    client.workspace.displayFile = uri => views.get(uri) ?? null;
    const sourceView = views.get(source);
    function apply(edits) {
        for (const {uri, from, to, lines} of edits) {
            views.get(uri).dispatch({changes: {from, to, insert: text(lines)}});
        }
    }
    try {
        await tick();
        const opens = wire.splice(0);
        assert(opens.length === views.size && opens.every(m => m.method === 'textDocument/didOpen'),
            'unexpected opening wire');
        apply(scenario.prepare);
        assert(sourceView.state.selection.main.head === scenario.head, 'head changed');
        assert(findReferences(sourceView), 'real Find References command declined');
        await tick();
        const request = wire.pop();
        assert(request?.method === method, 'missing reference request');
        const before = wire.splice(0).map(m => m.method);
        const mapping = client.activeMappings.at(-1); // The command's own mapping; read only.
        assert(mapping, 'missing command mapping');
        const sample = () => scenario.result?.map(({uri, range}) => views.has(uri)
            ? [mapping.mapPosition(uri, range.start, 1), mapping.mapPosition(uri, range.end, -1)]
            : null) ?? null;
        const original = sample();
        const synced = [];
        for (const edits of scenario.syncs) {
            apply(edits);
            client.sync();
            await tick();
            synced.push(wire.splice(0).map(m => m.method));
        }
        apply(scenario.pending);
        for (const uri of scenario.close ?? []) {
            views.get(uri).destroy();
            views.delete(uri);
        }
        if (scenario.close) await tick();
        const closed = wire.splice(0).map(m => m.method);
        assert(closed.length === (scenario.close?.length ?? 0) &&
            closed.every(m => m === 'textDocument/didClose'), 'unexpected close wire');
        reply(request.id, scenario.result);
        await tick();
        assert(wire.length === 0, 'pending edits were sent before resolution');
        const panel = sourceView.dom.querySelector('.cm-lsp-reference-panel');
        const display = panel ? [...panel.children].map(child => {
            if (child.className === 'cm-lsp-reference-file') return {header: child.textContent};
            const line = child.querySelector('span'), strong = child.querySelector('strong');
            return {line: Number.parseInt(line.textContent),
                before: units(line.nextSibling === strong ? '' : line.nextSibling.textContent),
                matched: units(strong.textContent), after: units(strong.nextSibling?.textContent ?? '')};
        }) : null;
        const mapped = sample();
        assert(Boolean(panel) === Boolean(mapped?.some(Boolean)), 'unexpected panel visibility');
        const interactions = [];
        let afterPanel = [];
        if (panel) {
            assert(document.activeElement === panel, 'panel did not take focus');
            const options = [...panel.querySelectorAll('[role="option"]')];
            const active = () => options.findIndex(option => option.getAttribute('aria-selected') === 'true');
            assert(active() === 0, 'first row must be selected');
            const first = scenario.result.find(ref => views.has(ref.uri));
            afterPanel = [edit(first.uri, mapping.mapPosition(first.uri, first.range.start, 1), [[0xdbce]])];
            apply(afterPanel);
            async function record(action, event, dispatch) {
                jumps.length = 0;
                dispatch(event);
                await tick();
                interactions.push({...action, handled: event.defaultPrevented, row: active(),
                    open: panel.isConnected, jumps: [...jumps]});
            }
            for (const [key, keyCode] of [['ArrowUp', 38], ['PageDown', 34], ['PageUp', 33], ['Home', 36],
                ['End', 35], ['ArrowDown', 40], ['Enter', 13], ['Enter', 10], ['Other', 65], [' ', 32]]) {
                await record({key}, new KeyboardEvent('keydown', {key, keyCode, bubbles: true, cancelable: true}),
                    event => panel.dispatchEvent(event));
            }
            const click = options.length > 2 ? 2 : 0;
            await record({click}, new MouseEvent('click', {bubbles: true, cancelable: true}),
                event => options[click].querySelector('strong').dispatchEvent(event));
            await record({key: 'Escape'}, new KeyboardEvent('keydown', {key: 'Escape', keyCode: 27, bubbles: true, cancelable: true}),
                event => panel.dispatchEvent(event));
            assert(sourceView.hasFocus, 'Escape did not return editor focus');
        }
        rows.push({...scenario, method: request.method, params: request.params, before, synced,
            original, mapped, display, afterPanel, interactions});
    } finally {
        for (const view of views.values()) view.destroy();
        client.disconnect();
    }
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
