// node html_css_unit_completion.mjs <offline npm archives>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide offline npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'html-css-unit-completion.'));
const units = text => text.split('').map(unit => unit.charCodeAt(0));
try {
    const {load, pins} = pinnedModules(archives, scratch);
    for (const {name, version, tarball} of pins.values()) {
        const file = tarball?.split('/').at(-1) ?? `${name.split('/').at(-1)}-${version}.tgz`;
        assert(existsSync(join(archives, name.replace('/', '__'), file)));
    }
    const {EditorState, Text} = await load('@codemirror/state');
    const {syntaxTree} = await load('@codemirror/language');
    const {html, htmlLanguage} = await load('@codemirror/lang-html');
    const {cssCompletionSource, defineCSSCompletionSource} = await load('@codemirror/lang-css');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    function check(result) {
        if (!result) return null;
        const indices = new Set([0, 1, result.options.length - 1,
            ...result.options.flatMap((item, i) => /^(red|--theme|--local|color|article)$/.test(item.label) ? [i] : [])]);
        return [result.from, result.to ?? null, result.options.length,
            [...indices].filter(i => i >= 0 && i < result.options.length).sort((a, b) => a - b)
                .map(i => [i, units(result.options[i].label), result.options[i].type]),
            ['', '-', '--', 'x', 'x y'].map(value => result.validFor.test(value))];
    }
    const rows = [
        {name: 'stylesheet body', lines: ['😀<style>a {--theme: 1; color: var(--theme); display: block;}</style>'],
            needles: [['<style>', 7], ['display:', 3], [' block', 3], ['var(', 4], ['--theme)', 3], ['</style>', 0], ['</style>', 2]]},
        {name: 'quoted styles', lines: ['<p title="😀\ud800" style="--local: 1; color: var(--local); display: block">x</p>'],
            needles: [['style="', 7], ['--local:', 4], ['color:', 4], ['var(', 4], ['--local)', 4], [' block', 3], ['">x', 0], ['">x', 1]]},
        {name: 'unquoted styles', lines: ['<p style=color:red>😀</p>'],
            needles: [['color:red', 0], ['color:red', 3], ['color:red', 7], ['color:red', 9]]},
        {name: 'empty stylesheet and attribute', lines: ['<style></style><p style="">x</p>'],
            needles: [['</style>', 0], ['"">', 1]]},
        {name: 'stored breaks and invalid MIME', lines: ['<style>/*😀\ud800\r*/', 'a{color: red}</style><style lang=scss>a{color:blue}</style>'],
            needles: [['color: red', 3], ['color: red', 9], ['color:blue', 3]]},
        {name: 'stock syntax alone', configured: false, lines: ['<p style="color:red">😀</p>'],
            needles: [['color:red', 3], ['color:red', 7]]},
    ];
    for (const {name, lines, needles, configured = true} of rows) {
        const extension = configured ? html({autoCloseTags: false}) : htmlLanguage;
        const doc = Text.of(lines);
        const source = doc.toString();
        const probes = [];
        for (const [needle, offset] of needles) {
            const state = EditorState.create({doc, extensions: extension});
            const index = source.indexOf(needle);
            assert(index >= 0, `${name}: missing ${needle}`);
            const pos = index + offset;
            const node = syntaxTree(state).resolveInner(pos, -1);
            const trace = [];
            const custom = defineCSSCompletionSource(probe => {
                const n = probe.node ?? probe;
                trace.push([n.name, n.parent?.name ?? null, n.from, n.to]);
                return /^(PropertyName|VariableName)$/.test(n.name);
            });
            const altered = custom(new CompletionContext(state, pos, true));
            probes.push({pos,
                cssSource: state.languageDataAt('autocomplete', pos).includes(cssCompletionSource),
                node: [node.name, node.from, node.to],
                stock: [false, true].map(explicit => check(cssCompletionSource(new CompletionContext(state, pos, explicit)))),
                altered: check(altered),
                trace: trace.filter(row => row[0] === 'StyleSheet' || row[0] === 'Styles')});
        }
        let warmStock;
        if (name === 'quoted styles') {
            const state = EditorState.create({doc, extensions: extension});
            // A left query at the opening quote can cache the outer value.
            warmStock = probes.slice(0, 2).map(({pos}) => check(cssCompletionSource(new CompletionContext(state, pos, true))));
            assert.deepEqual(warmStock, [null, null]);
            assert(probes[1].stock[1]);
            cssCompletionSource(new CompletionContext(state, doc.length, true));
            assert.deepEqual(check(cssCompletionSource(new CompletionContext(state, probes[1].pos, true))), probes[1].stock[1]);
        }
        console.log(JSON.stringify({name, lines: lines.map(units), configured, probes, warmStock}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
