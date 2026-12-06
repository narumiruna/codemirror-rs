// node css_nested_rules_utf16.mjs <local npm archives> [--emit]
import assert from 'node:assert/strict';
import {mkdtempSync, readFileSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const units = text => text.split('').map(ch => ch.charCodeAt(0));
const nest = (selectors, body) => selectors.join(' {\n') + ' {\n' + body + '\n}'.repeat(selectors.length);
const variables = '--\uD800tone: red; --😀accent: blue; --\uDC00fallback: green;';
const cases = [
    ['nested pseudo-classes', 'StyleSheet', true,
        '/* 😀\uD800 */\n' + nest(Array.from({length: 24}, (_, i) => i % 2 ? 'a:hover' : 'button:focus'), variables)
        + '\n.outside { color: var(--§); }'],
    ['nested pseudo-elements and classes in Styles', 'Styles', true,
        '/* \uDC00😀 */\n' + nest(Array.from({length: 32}, (_, i) => i % 2 ? 'a:hover' : 'em::before'), variables)
        + '\ncolor: var(--§);'],
    ['recover a stray token in nested rules', 'StyleSheet', false,
        '/* 😀\uDC00 */\n' + nest(Array(18).fill('a:hover'), '?\n' + variables)
        + '\n.outside { color: var(--§); }'],
    ['keep declarations beside nested rules', 'StyleSheet', true,
        'a { color: red; a:hover { ' + variables + ' } color: var(--§); }'],
];

const scratch = mkdtempSync(join(tmpdir(), 'css-nested-rules-'));
try {
    const {pins, load, installed} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {cssLanguage, cssCompletionSource, css} = await load('@codemirror/lang-css');
    const {EditorState} = await load('@codemirror/state');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {forceParsing, syntaxTree} = await load('@codemirror/language');
    assert.equal(pins.get('@codemirror/lang-css').version, '6.3.1');
    assert.equal(pins.get('@lezer/css').version, '1.3.9');
    const rows = [{pins: [...installed.keys()].sort().map(name => {
        const {version, integrity} = pins.get(name);
        return [name, version, integrity];
    })}];
    const nodes = tree => {
        const rows = [];
        let depth = 0;
        tree.iterate({enter(n) { rows.push([depth++, n.type.id, n.from, n.to]); }, leave() { depth--; }});
        return rows;
    };
    for (const [name, top, valid, marked] of cases) {
        const pos = marked.indexOf('§');
        const doc = marked.replace('§', '');
        const language = cssLanguage.configure({top});
        let strict;
        try {
            strict = nodes(language.parser.configure({strict: true}).parse(doc));
        } catch (error) {
            const match = /^No parse at (\d+)$/.exec(error.message);
            if (!(error instanceof SyntaxError) || !match) throw error;
            strict = Number(match[1]);
        }
        assert.equal(Array.isArray(strict), valid, name);
        const view = {
            state: EditorState.create({doc, extensions: [language, css().support]}),
            dispatch(spec) { this.state = this.state.update(spec).state; },
        };
        assert(forceParsing(view, doc.length, 5000), name);
        const {state} = view;
        const tree = syntaxTree(state);
        const recovering = nodes(tree);
        if (valid) assert.deepEqual(recovering, strict, name);
        const [source] = state.languageDataAt('autocomplete', pos);
        assert.equal(source, cssCompletionSource);
        const result = source(new CompletionContext(state, pos, false));
        assert.equal(result.from, pos - 2, name);
        assert.deepEqual(result.options.map(o => o.label), ['--\uD800tone', '--😀accent', '--\uDC00fallback'], name);
        const completion = [result.from, result.to ?? null, result.options.map(o => [units(o.label), o.type])];
        rows.push({name, top, units: units(doc), pos, strict, recovering: valid ? null : recovering, completion});
    }
    const actual = rows.map(row => JSON.stringify(row)).join('\n') + '\n';
    if (process.argv.includes('--emit')) process.stdout.write(actual);
    else {
        assert.equal(actual, readFileSync(new URL('./css_nested_rules_utf16.jsonl', import.meta.url), 'utf8'));
        console.log(`${cases.length} CSS nested rule snapshots matched`);
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
