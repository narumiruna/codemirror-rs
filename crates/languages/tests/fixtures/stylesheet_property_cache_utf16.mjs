// node stylesheet_property_cache_utf16.mjs <npm archives directory> > stylesheet_property_cache_utf16.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide an npm archives directory');
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
const samples = ['', 'a', '-x', '-', '--', '--tone', 'é', 'a b', 'x:'];
const styles = {
    empty: {cssText: '', cssFloat: '', item() {}},
    first: Object.assign(Object.create({WebkitMask: '', inheritedKey: '', ignored: 1}), {
        color: '', backgroundColor: '', 'background-color': '', cssText: '', '1': '',
        '\ud800': '', '😀': '', '\ue000': '', boxed: new String('not a primitive'),
    }),
    later: {width: ''},
};
const cases = Object.fromEntries([
    ['css', 'css', '/*😀\ud800*/\na { co¦lor: red; }'],
    ['gap', 'css', 'a { ¦ }'],
    ['variable', 'css', 'a { --tone: red; color: var(--to¦ne); }'],
    ['custom', 'custom', 'a { co¦lor: red; }'],
    ['less', 'less', 'a { co¦lor: red; }'],
    ['scss', 'scss', 'a { co¦lor: red; }'],
    ['sass', 'sass', 'a\n  co¦lor: red\n'],
    ['attribute', 'html', '😀<p style="co¦lor: red"></p>'],
    ['attributeGap', 'html', '😀<p style="color: red; ¦ "></p>'],
    ['element', 'html', '<style>a { co¦lor: red; }</style>'],
].map(([name, language, marked]) => [name, {
    language, pos: marked.indexOf('¦'), lines: marked.replace('¦', '').split('\n').map(units),
}]));

const emit = row => console.log(JSON.stringify(row));
async function capture(name, steps, metadata = false) {
    // Each unpacked copy has a separate ESM property cache.
    const scratch = mkdtempSync(join(tmpdir(), 'stylesheet-property-cache-'));
    try {
        const {load, installed, pins} = pinnedModules(resolve(process.argv[2]), scratch);
        const {css, cssLanguage, defineCSSCompletionSource} = await load('@codemirror/lang-css');
        const {less} = await load('@codemirror/lang-less');
        const {sass} = await load('@codemirror/lang-sass');
        const {html} = await load('@codemirror/lang-html');
        const {EditorState, Text} = await load('@codemirror/state');
        const {CompletionContext} = await load('@codemirror/autocomplete');
        const custom = defineCSSCompletionSource(() => false);
        const support = {css: css(), less: less(), scss: sass(), sass: sass({indented: true}), html: html(),
            custom: [cssLanguage, cssLanguage.data.of({autocomplete: custom})]};
        const states = Object.fromEntries(Object.entries(cases).map(([key, {language, lines}]) => [key,
            EditorState.create({doc: Text.of(lines.map(line => String.fromCharCode(...line))),
                extensions: support[language]})]));
        if (metadata) {
            const keys = Object.entries(styles).map(([key, style]) => {
                const keys = [];
                for (const prop in style) if (typeof style[prop] === 'string') keys.push(units(prop));
                return [key, keys];
            });
            emit({pins: Array.from(installed.keys()).sort().map(name => {
                const {version, integrity} = pins.get(name);
                return [name, version, integrity];
            }), samples: samples.map(units), cases, keys: Object.fromEntries(keys)});
        }
        let checked = false;
        const ids = new Map();
        const actual = steps.map(([host, key, explicit = false]) => {
            checked = false;
            delete globalThis.document;
            if (host !== 'no-document') globalThis.document = {get body() {
                checked = true;
                return host === 'no-body' ? null : {style: styles[host]};
            }};
            const {pos} = cases[key], state = states[key];
            const sources = state.languageDataAt('autocomplete', pos);
            assert.equal(sources.length, 1, key);
            const result = sources[0](new CompletionContext(state, pos, explicit));
            const step = {host, key, explicit, checked: host === 'no-document' ? null : checked, result: null};
            if (result) {
                assert.deepEqual(Object.keys(result), ['from', 'options', 'validFor']);
                if (!ids.has(result.options)) ids.set(result.options, ids.size);
                step.result = {from: result.from, set: ids.get(result.options),
                    valid: samples.map(text => result.validFor.test(text))};
            }
            return step;
        });
        const sets = Array.from(ids.keys(), options => options.map(({label, type, apply}) =>
            [units(label), type, apply === undefined ? null : units(apply)]));
        emit({name, steps: actual, sets});
    } finally {
        delete globalThis.document;
        rmSync(scratch, {recursive: true, force: true});
    }
}

await capture('late populated cache', [
    ['later', 'variable'], ['later', 'gap'], ['later', 'attributeGap'],
    ['no-document', 'css'], ['no-body', 'css'], ['no-body', 'gap', true],
    ['first', 'gap', true], ['later', 'less'], ['no-body', 'scss'],
    ['no-document', 'sass'], ['later', 'attribute'], ['later', 'attributeGap', true],
    ['later', 'element'], ['later', 'custom'],
    ['later', 'variable'], ['later', 'css'],
], true);
await capture('empty cache', [
    ['no-body', 'attribute'], ['empty', 'attribute'], ['first', 'element'],
    ['first', 'css'], ['first', 'less'], ['first', 'scss'], ['first', 'sass'], ['first', 'gap', true],
]);
