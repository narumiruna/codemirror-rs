// node vue_completion_utf16.mjs <offline npm archives> > vue_completion_utf16.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local SHA-512-pinned npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'vue-completion-'));
const units = value => value.split('').map(ch => ch.charCodeAt(0));
const validity = ['', 'foo', '\ud800😀', 'x y', '</div', 'a"', 'a\'', '-', '--a', '/p', 'ret', '😀\r'];
const marker = '\u0001';

try {
    const {load, pins, installed} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        const archive = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(archive), `missing offline archive: ${archive}`);
    }
    for (const [name, version] of Object.entries({
        '@codemirror/lang-vue': '0.1.3', '@codemirror/lang-html': '6.4.12',
        '@codemirror/lang-css': '6.3.1', '@codemirror/lang-javascript': '6.2.5',
    })) assert.equal(pins.get(name).version, version);
    const {vue, vueLanguage} = await load('@codemirror/lang-vue');
    const {localCompletionSource} = await load('@codemirror/lang-javascript');
    const {EditorState, Text} = await load('@codemirror/state');
    const {forceParsing, syntaxTree} = await load('@codemirror/language');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const bundle = vue();

    function query(input, bare = false) {
        let pos, offset = 0;
        const lines = input.map(line => {
            const at = line.indexOf(marker);
            if (at >= 0) {
                assert.equal(pos, undefined);
                pos = offset + at;
                line = line.slice(0, at) + line.slice(at + 1);
                assert(!line.includes(marker));
            }
            offset += line.length + 1;
            return line;
        });
        assert.notEqual(pos, undefined);
        const view = {state: EditorState.create({doc: Text.of(lines), selection: {anchor: pos},
            extensions: [bare ? vueLanguage : bundle, EditorState.lineSeparator.of('|')]}),
            dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, view.state.doc.length, 5000));
        const {state} = view, tree = syntaxTree(state);
        function fresh(run) {
            tree.resolve(0, 1);
            tree.resolveInner(0, 1);
            return run();
        }
        return {state, pos, lines: lines.map(units), fresh,
            sources: side => fresh(() => state.languageDataAt('autocomplete', pos, side))};
    }

    const [markup] = query([`<div cl${marker}ass="x">body</div>`]).sources(-1);
    const [fixed, local] = query([`<script>ret${marker}</script>`]).sources(-1);
    const [css] = query([`<style>p{display:no${marker}ne}</style>`]).sources(-1);
    assert.equal(local, localCompletionSource);
    const sources = new Map([[markup, 'html'], [fixed, 'fixed'], [local, 'local'], [css, 'css']]);
    assert.equal(sources.size, 4);
    assert(!sources.has(undefined));

    const catalogs = [], keys = new Map();
    function encode(result) {
        if (!result) return null;
        const options = result.options.map(item => [units(item.label), item.type ?? null,
            item.detail ? units(item.detail) : null,
            typeof item.apply === 'function' ? true : item.apply == null ? null : units(item.apply),
            item.boost ?? null]);
        const key = JSON.stringify(options);
        if (!keys.has(key)) { keys.set(key, catalogs.length); catalogs.push(options); }
        const valid = result.validFor && new RegExp(`^(?:${result.validFor.source})$`, result.validFor.flags);
        return [result.from, result.to ?? null, keys.get(key), result.filter ?? true,
            result.commitCharacters ?? [], valid ? validity.map(value => valid.test(value)) : null];
    }

    const rows = [];
    for (const [name, input, bare] of [
        ['root markup', [`<${marker}`]],
        ['self-closing tag attribute', [`<Panel cl${marker}ass="x"/>`]],
        ['ordinary attribute value', [`<input type="te${marker}xt">`]],
        ['close tag retains astral name units and case', [`<F😀><b /></F${marker}>`]],
        ['between tags', [`<div><p/>${marker}<p/></div>`]],
        ['plain template text masks HTML', [`<p>😀\ud800hel${marker}lo</p>`]],
        ['before plain text', [`<p>${marker}hello</p>`]],
        ['after plain text', [`<p>hello${marker}</p>`]],
        ['directive name masks HTML', [`<p v-bi${marker}nd:class="x"/>`]],
        ['directive quote masks HTML', [`<p :class="${marker}x"/>`]],
        ['interpolation opener masks HTML', [`<p>{{${marker}x}}</p>`]],
        ['interpolation empty', [`<p>{{${marker}}}</p>`]],
        ['interpolation identifier', [`<p>😀\ud800{{ ret${marker} }}</p>`]],
        ['interpolation end', [`<p>{{ret${marker}}}</p>`]],
        ['interpolation member suppression', [`<p>{{ user.na${marker}me }}</p>`]],
        ['directive string suppression', [`<p :class="'a${marker}b'"/>`]],
        ['interpolation local scopes', ['<script>const componentOnly = 0;</script>', '<p>😀\ud800{{ ((outer) => {',
            '  const value𐐀 = 1;', '  let render = (inner) => {', `    return va${marker}lue𐐀 + outer + inner;`,
            '  };', '  return render;', '})(1) }}</p>']],
        ['directive local scope', [`<p @click="(event) => { const value = 1; return va${marker}lue; }"/>`]],
        ['script local scope and UTF-16', ['<template><P/></template>', '<script>/*😀\udc00\r*/',
            'const value𐐀 = 1;', `function render(arg) { return va${marker}lue𐐀 + arg; }</script>`]],
        ['TypeScript script keeps the JS catalog', [`<script lang="ts">const value: T = thing; val${marker}ue;</script>`]],
        ['TSX script suppresses inside JSX text', [`<script type="text/typescript-jsx">const el: T = <div>he${marker}llo</div>;</script>`]],
        ['importmap expression', [`<script type="importmap">{"imports": {"a": ret${marker}}}</script>`]],
        ['script start', [`<script>${marker}ret</script>`]],
        ['script start with Vue opener mount', [`<script :x="y">${marker}ret</script>`]],
        ['script end', [`<script>ret${marker}</script>`]],
        ['empty script', [`<script>${marker}</script>`]],
        ['script type ignored', [`<script type="text/plain">ret${marker}</script>`]],
        ['ordinary event attribute script', [`<p onclick="let value = 1; va${marker}lue"/>`]],
        ['style value', [`<style>p { display: no${marker}ne }</style>`]],
        ['style variable', ['<style>/*😀\ud800*/', `p { --tone: red; color: var(--to${marker}ne) }</style>`]],
        ['style property without DOM options', [`<style>p { dis${marker}play: block }</style>`]],
        ['style start', [`<style>${marker}p { display: none }</style>`]],
        ['style end', [`<style>p { display: none }${marker}</style>`]],
        ['style attribute', [`<p style="display: no${marker}ne"/>`]],
        ['quoted style start', [`<p style="${marker}display: none"/>`]],
        ['quoted style end', [`<p style="display: none${marker}"/>`]],
        ['unquoted style attribute', [`<p style=display:no${marker}ne />`]],
        ['style lang ignored', [`<style lang="scss">p { display: no${marker}ne }</style>`]],
        ['bare Vue markup', [`<p cl${marker}ass="x"/>`], true],
        ['bare Vue expression', [`<p>{{ ret${marker} }}</p>`], true],
        ['bare Vue style', [`<style>p { display: no${marker}ne }</style>`], true],
    ]) {
        const {state, pos, lines, fresh, sources: at} = query(input, bare);
        const ids = side => at(side).map(source => {
            assert(sources.has(source), `unknown source in ${name}`);
            return sources.get(source);
        });
        const results = at(-1).map(source => [false, true].map(explicit => fresh(() =>
            encode(source(new CompletionContext(state, pos, explicit))))));
        rows.push({name, lines, pos, bare: !!bare, sides: [-1, 1].map(ids), results});
    }
    console.log(JSON.stringify({pins: [...installed.keys()].sort().map(name => {
        const {version, integrity} = pins.get(name);
        return [name, version, integrity];
    }), validity: validity.map(units), catalogs}));
    for (const row of rows) console.log(JSON.stringify(row));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
