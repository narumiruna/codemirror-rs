// Public @codemirror/lsp-client 6.3.1 methods in a mounted editor. Never mount the HTML.
import {Text} from '@codemirror/state';
import {EditorView} from '@codemirror/view';
import {HighlightStyle, syntaxHighlighting} from '@codemirror/language';
import {pythonLanguage} from '@codemirror/lang-python';
import {tags} from '@lezer/highlight';
import {LSPClient, LSPPlugin} from '@codemirror/lsp-client';

const rows = [], calls = [];
const client = new LSPClient({
    highlightLanguage(name) { calls.push(['language', name ?? null]); return name === 'alias' ? pythonLanguage : null; },
    sanitizeHTML(html) { calls.push(['html', html]); return 'host-result'; },
});
const view = new EditorView({parent: document.body, doc: '🦀a\nb', extensions: [
    pythonLanguage, syntaxHighlighting(HighlightStyle.define([{tag: tags.controlKeyword, class: 'local-keyword'}])),
    client.plugin('memory:doc'),
]});
const plugin = LSPPlugin.get(view);
const inputs = [
    ['default', '<x>&\n\ud800'], ['legacy', '**bold**', 'markdown'],
    ['explicit', {kind: 'plaintext', value: '**literal**'}, 'markdown'],
    ['nonstandard-kind', {kind: 'extension', value: '**bold**'}],
    ['blocks', '# Title\n\n> quote\n\n- [x] **one**\n- ~two~\n\n| left | right |\n| --- | --- |\n| a | b |\n\n---', 'markdown'],
    ['links', '[local](memory:x) https://example.invalid/ ![alt](image.invalid)\n\n<a title="raw">literal</a>', 'markdown'],
    ['inline-boundaries', String.raw`www.example.invalid, https://e.invalid/a(b)). mail+x@e.invalid ftp://e.invalid/a

\*literal\* https\://escaped.invalid/ [www.label.invalid](memory:label) <me@e.invalid>`, 'markdown'],
    ['literal-code', '`https://inline.invalid`\n\n```sample\nwww.fence.invalid\n```', 'markdown'],
    ['path-delimiters', 'https://e.invalid/a*b*c [manual](memory:doc "Manual title")', 'markdown'],
    ['entities', 'Read https://e.invalid/a&amp;b.', 'markdown'],
    ['fences', '```alias\nreturn 1\n```\n\n```python\nreturn 2\n```\n\n```unknown\n<a>\n```\n\n    plain', 'markdown'],
];
const nestedHook = '> x\n>   y\n>\n> - ```alias\n>   return 1\n>   return 2\n>   ```\n\n    <&>\n';
for (const [name, value, kind] of [...inputs, ['nested-hook', nestedHook, 'markdown']]) {
    const result = plugin.docToHTML(value, kind);
    rows.push({name, result, calls: calls.splice(0)});
}
const rawClient = new LSPClient(), rawView = new EditorView({extensions: rawClient.plugin('memory:raw')});
rows.push({name: 'no-callback', html: LSPPlugin.get(rawView).docToHTML('[x](memory:local)', 'markdown')});
// Compare returned strings, not parsed DOM. The script-like text is never mounted.
const stock = LSPPlugin.get(rawView);
for (const [name, value, kind] of [...inputs,
    ['references', '[read][ref] and ` <&> `\r\n\r\n[ref]: <memory:x> "A & B"', 'markdown'],
    ['raw-units', '<script>not executable</script>\n\n\ud800 A\u0000B \udfff', 'markdown'],
    ['loose-list', '4. first\n\n   second\\\n   next\n\n5. last &copy;', 'markdown'],
    ['invalid-uri', '[label](a\ud800) ~~struck~~', 'markdown'],
    ['inline-units', '"\' & &copy; `&copy; \udfff` <i title="\ud800">🦀</i> \u{f0026}\u{fd800}\ufffd', 'markdown'],
    ['raw-eof', '<div data-local="\udfff">&copy;\r\n\ud800</div>', 'markdown'],
    ['fence-units', '> ~~~lang\udfff extra\r\n> \ud800 &copy; <\r\n> \r\n> ~~~', 'markdown'],
    ['image-uri', '![**diagram** `x`](<a b/🦀> "a & b") ![\ud800](invalid\udfff)', 'markdown'],
    ['aligned', '| x | y | z |\n| :- | :-: | -: |\n| a | b | c |', 'markdown'],
    ['raw-inline', 'See <a href="#x">www.local.test</a> and <code> <&> & </code>.', 'markdown'],
    ['loose-task', '- [ ] one\n\n  two', 'markdown'],
    ['paragraph-spaces', '  a \n  soft  \n   hard \n', 'markdown'],
    ['entity-tail', 'https://e.invalid/a&amp;b&amp;. \\&copy; &#00000065;', 'markdown'],
]) {
    rows.push({name: 'stock-' + name, input: typeof value === 'string' ? value : value.value,
        kind: value.kind ?? kind ?? 'plaintext', html: stock.docToHTML(value, kind)});
}
rawView.destroy();
const old = view.state.doc;
view.dispatch({changes: {from: 0, insert: 'x\n'}});
function outcome(f) { try { return f(); } catch (e) { return e.name; } }
rows.push({name: 'positions', values: [plugin.toPosition(2), plugin.toPosition(1, old), plugin.fromPosition({line: 1, character: 1}),
    plugin.fromPosition({line: 0, character: 4}, old), plugin.fromPosition({line: 0, character: -1}, old),
    outcome(() => plugin.toPosition(6, old)), outcome(() => plugin.fromPosition({line: 3, character: 0}, old)),
    plugin.toPosition(2, Text.of(['a\rb', 'c']))]});

rows.push({name: 'raw-positions', values: [plugin.toPosition(3.5, old),
    plugin.fromPosition({line: 0.5, character: -5.25}, old), plugin.fromPosition({line: 0, character: 2 ** 32}, old),
    outcome(() => plugin.toPosition(-1, old)), outcome(() => plugin.fromPosition({line: -1, character: 0}, old))]});

let receive;
const admitted = [], cancels = [], shared = {v: 1}, equal = {v: 1};
const connected = client.connect({subscribe(fn) { receive = fn; }, unsubscribe() {}, send(body) {
    const m = JSON.parse(body);
    if (m.method === 'initialize') queueMicrotask(() => receive(JSON.stringify({jsonrpc: '2.0', id: m.id, result: {capabilities: {}}})));
    else if (m.method === 'test/local') admitted.push(m.id);
    else if (m.method === '$/cancelRequest') cancels.push(m.params.id);
}});
const a = client.request('test/local', shared), b = client.request('test/local', shared), c = client.request('test/local', equal);
client.cancelRequest(shared); // not admitted until initializing resolves
await connected.initializing; await Promise.resolve();
if (admitted.length !== 3) throw Error('missing requests');
client.cancelRequest({v: 1}); client.cancelRequest(shared); client.cancelRequest(shared); client.cancelRequest(equal);
const reply = (i, result) => receive(JSON.stringify({jsonrpc: '2.0', id: admitted[i], result}));
reply(0, 'first'); const first = await a;
client.cancelRequest(shared); reply(2, 'third'); reply(1, 'second');
client.cancelRequest(shared); client.cancelRequest(equal); await Promise.resolve();
rows.push({name: 'cancel', targets: cancels.map(id => admitted.indexOf(id)), results: [first, await b, await c]});
view.destroy(); client.disconnect();
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
