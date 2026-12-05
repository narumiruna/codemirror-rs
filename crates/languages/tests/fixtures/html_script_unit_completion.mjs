// node html_script_unit_completion.mjs <offline npm archives>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide offline npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'html-js-unit-completion.'));
const units = s => s.split('').map(unit => unit.charCodeAt(0));
try {
    const {pins, load} = pinnedModules(archives, scratch);
    for (const {name, version, tarball} of pins.values()) {
        const file = tarball?.split('/').at(-1) ?? `${name.split('/').at(-1)}-${version}.tgz`;
        assert(existsSync(join(archives, name.replace('/', '__'), file)));
    }
    const {EditorState, Text} = await load('@codemirror/state');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {html, htmlLanguage} = await load('@codemirror/lang-html');
    const {localCompletionSource} = await load('@codemirror/lang-javascript');
    function value(result) {
        return result ? [result.from, result.to ?? null, result.options.map(o => [units(o.label), o.type]),
            ['', 'foo', 'x😀', 'x y', '\ud800'].map(label => result.validFor.test(label))] : null;
    }
    for (const [name, marked, support = true] of [
        ['script scope after a stored break and a comment', ['😀<script>/*\ud800\r*/ let outer = 1;', 'function f(inner) { out| }</script>']],
        ['typescript scope', ['<script type="text/typescript">type Model = {id: number}; const count = 1; cou|</script>']],
        ['JSX text suppresses the source', ['<script type="text/jsx">let local = 0; const View = () => <div>he|llo</div>;</script>']],
        ['JSX expression reads the script scope', ['<script type="text/jsx">let local = 0; const View = () => <div>{lo|}</div>;</script>']],
        ['TSX expression reads typed locals', ['<script type="text/typescript-jsx">type Model = {}; let model: Model; <div>{m|}</div></script>']],
        ['JSON-like expression suppresses source in the string', ['<script type="importmap">{"imports":{"x":"😀\ud800|"}}</script>']],
        ['quoted event attribute', ['<p onclick="let item = 1; alert(it|)">x</p>']],
        ['unquoted event attribute', ['<p onclick=foo(ob|)>x</p>']],
        ['stock parser without separate support', ['<script>let data = 1; da|</script>'], false],
    ]) {
        let offset = 0, pos;
        const lines = marked.map(line => {
            const hit = line.indexOf('|');
            const text = hit < 0 ? line : line.slice(0, hit) + line.slice(hit + 1);
            if (hit >= 0) pos = offset + hit;
            offset += text.length + 1;
            return text;
        });
        assert.notEqual(pos, undefined);
        const doc = Text.of(lines);
        const state = EditorState.create({doc, extensions: support ? html({autoCloseTags: false}) : htmlLanguage});
        const registered = state.languageDataAt('autocomplete', pos).includes(localCompletionSource);
        const results = [false, true].map(explicit => value(localCompletionSource(new CompletionContext(state, pos, explicit))));
        console.log(JSON.stringify({name, lines: lines.map(units), pos, support, registered, results}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
