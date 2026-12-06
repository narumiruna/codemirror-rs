// node javascript_scope_utf16.mjs <offline npm archives> > javascript_scope_utf16.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local SHA-512-pinned npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'javascript-scope-utf16.'));
const units = text => text.split('').map(ch => ch.charCodeAt(0));
const emit = row => console.log(JSON.stringify(row));
try {
    const {load, pins, installed} = pinnedModules(archives, scratch, {offline: true});
    assert.equal(pins.get('@codemirror/lang-javascript').version, '6.2.5');
    const {EditorState, Text} = await load('@codemirror/state');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {completionPath, javascriptLanguage, scopeCompletionSource, tsxLanguage} = await load('@codemirror/lang-javascript');
    const {html} = await load('@codemirror/lang-html');
    const {markdown} = await load('@codemirror/lang-markdown');
    const codeParsers = new Map([['js', javascriptLanguage], ['tsx', tsxLanguage]]);
    const parsers = {js: javascriptLanguage, html: html({autoCloseTags: false}),
        markdown: markdown({codeLanguages: name => codeParsers.get(name) ?? null})};
    emit({archives: [...installed.keys()].sort().map(name => {
        const {version, integrity} = pins.get(name);
        return [name, version, integrity];
    })});

    const obj = (properties, proto = null) => Object.assign(Object.create(proto), properties);
    const leaf = {read() {}, Ready() {}, done: 1};
    Object.setPrototypeOf(leaf, null);
    const helper = () => {};
    delete helper.name;
    delete helper.length;
    Object.setPrototypeOf(helper, null);
    helper.read = () => {};
    const env = obj({sub: leaf, Store() {}, start() {}, price: 1, '𐐀tag': 1},
        obj({price() {}, load() {}, old: 1}, obj({last: 1, load: 1})));
    const root = obj({env, Helper: helper, run() {}, blocked: 0, $base: 1, 'a-b': 1, '¡no': 1, '\uffddno': 1},
        obj({env: leaf, blocked: leaf, masked: leaf, inherited: env, Run() {}}, obj({ancient: 1, env: leaf})));
    let getterCalls = 0;
    Object.defineProperty(root, 'masked', {get() { getterCalls++; throw Error('not available'); }});
    const source = scopeCompletionSource(root);
    const data = javascriptLanguage.data.of({autocomplete: source});
    const validity = ['', 'x1_$', ' x', '1', 'x\n', 'x\u00a0', '\u00a1', '𐐀', '\ud800', '\udc00'];
    emit({validity: validity.map(units)});

    for (const [mode, name, marked, separator = '::'] of [
        ['js', 'explicit empty and invalid mid-token start', ['¦w¦ord;¦']],
        ['js', 'short whole nodes, definitions and literals', [`return¦ 19¦; ${'1'.repeat(19)}¦; ${'1'.repeat(20)}¦; ${'v'.repeat(24)}¦; let lo¦cal; "str¦"; /r¦e/; \`t¦ext \${val¦}\`; // co¦mment`]],
        ['js', 'one stored break and a start within a surrogate pair', ['"😀";', 'wo¦rdsX¦;']],
        ['js', 'whole-node name uses LF rather than the configured separator', ['¦x', '¦y¦'], '\ud800'],
        ['js', 'member starts, optional chains and mid-token offset', ['/*\ud800*/ env.¦pr¦ice; env?.¦sub.¦re¦ad; inherited.sub.re¦ad; Helper.re¦ad;']],
        ['js', 'member gap, missing property and non-object targets', ['env ¦.price; env.¦; blocked.x¦; missing.x¦; env.sub.¦']],
        ['js', 'computed or indirect receivers, but an index expression can complete', ['env[ke¦y]¦.re¦ad; env["x¦"].¦read; (env).¦read; env().¦read; this.¦read;']],
        ['js', 'supplementary name and lone surrogate in comment', ['/* \udc00 */ env.\ud801¦\udc00tag¦;']],
        ['js', 'unpaired surrogate units in words', ['\ud800¦; env.\udc00¦; \udc00¦;']],
        ['js', 'raw spelling of escaped names', ['\\u0065nv.x¦; env.\\u0070ri¦ce;']],
        ['html', 'script mount with absolute offsets and stored break', ['<p>😀\udc00</p><script>/*\ud800*/', 'env?.sub.¦re¦ad¦</script>']],
        ['html', 'mount boundary and mid-token start before the mounted body', ['<script>¦w¦ord</script>']],
        ['html', 'typescript and JSX script mounts', ['<script type="text/typescript">(Helper as any).¦read; Helper.re¦ad</script><script type="text/jsx"><X>te¦xt{env.pr¦ice}</X></script>']],
        ['html', 'quoted and unquoted event mounts', ['<p onclick="env.sub.re¦ad" onload=env.pr¦ice>😀</p>']],
        ['markdown', 'fence start and a caret between surrogate units', ['prose 😀\udc00', '', '```js', '¦env.\ud801¦\udc00tag¦;', '```'], '\ud800'],
        ['markdown', 'member path across a quote prefix gap', ['> ```js', '> /* 😀\ud800 */ env?.sub.', '> ¦re¦ad¦;', '> ```']],
        ['markdown', 'TSX fence: text is blocked, but embedded expression is not', ['```tsx', 'type Local = string; <X>te¦xt{env.pr¦ice¦}</X>', '```']],
    ]) {
        let offset = 0;
        const positions = [];
        const lines = marked.map(line => {
            const pieces = line.split('¦');
            for (const piece of pieces.slice(0, -1)) {
                offset += piece.length;
                positions.push(offset);
            }
            offset += pieces.at(-1).length + 1;
            return pieces.join('');
        });
        const state = EditorState.create({doc: Text.of(lines), extensions: [
            parsers[mode],
            EditorState.lineSeparator.of(separator), data,
        ]});
        const checks = positions.map(pos => {
            const registered = state.languageDataAt('autocomplete', pos, -1).includes(source);
            const queries = [false, true].map(explicit => {
                const context = new CompletionContext(state, pos, explicit);
                const path = completionPath(context);
                const result = source(context);
                return {
                    path: path && [path.path.map(units), units(path.name)],
                    // Upstream can return a negative start. It is not a usable editor range.
                    result: result && result.from >= 0 ? [result.from, result.to ?? null,
                        result.filter !== false, result.options.map(o => [units(o.label), o.type, o.boost]),
                        validity.map(label => result.validFor.test(label))] : null,
                };
            });
            return {pos, registered, queries};
        });
        emit({mode, name, separator: units(separator), lines: lines.map(units), checks});
    }
    assert.equal(getterCalls, 1, 'the masked prototype name is omitted and the result is cached');
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
