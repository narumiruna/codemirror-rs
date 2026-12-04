// node css_completion_utf16.mjs <local npm archives> > css_completion_utf16.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'css-completion-'));
const emit = row => console.log(JSON.stringify(row));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
const samples = ['', 'a', '_2-x', '-x-', '-1', 'a--', '-', '--', '---', '--Ab_9-', '--é',
    '--😀', '\ud800', 'é', 'a.', 'a\n', '--\r', 'x\u2028', 'x\u2029'];

try {
    const {load, pins, installed} = pinnedModules(archives, scratch);
    // Prevent the shared loader from downloading anything.
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    const {css, cssLanguage, cssCompletionSource} = await load('@codemirror/lang-css');
    const {Compartment, EditorState, Text} = await load('@codemirror/state');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {forceParsing, syntaxTree} = await load('@codemirror/language');
    emit({pins: Array.from(installed.keys()).sort().map(name => {
        const {version, integrity} = pins.get(name);
        return [name, version, integrity];
    }), samples: samples.map(units)});

    const configure = (lines, extensions) => {
        const state = EditorState.create({doc: Text.of(lines),
            extensions: [EditorState.lineSeparator.of('|'), extensions]});
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, state.doc.length, 5000));
        return view.state;
    };
    const call = (state, pos, explicit) => cssCompletionSource(new CompletionContext(state, pos, explicit));
    const data = (state, pos) => {
        const sources = state.languageDataAt('autocomplete', pos);
        assert(sources.every(source => source === cssCompletionSource));
        return sources.length;
    };
    const option = ({label, type, apply}) => [units(label), type, apply === undefined ? null : units(apply)];
    const fixed = new Map();
    function query(name, marked, {top = 'StyleSheet', styled = false, padding = 0} = {}) {
        const lines = marked.split('\n');
        let pos = marked.indexOf('|');
        assert(pos >= 0 && pos === marked.lastIndexOf('|'));
        const i = lines.findIndex(line => line.includes('|'));
        lines[i] = lines[i].replace('|', '');
        const extension = top === 'StyleSheet' ? css() : [cssLanguage.configure({top}), css().support];
        const input = lines.slice();
        if (padding) {
            input[0] = '/*' + 'x'.repeat(padding) + '*/' + input[0];
            pos += padding + 4;
        }
        const state = configure(input, extension);
        assert.equal(data(state, pos), 1);
        const results = [false, true].map(explicit => {
            const result = call(state, pos, explicit);
            if (!result) return null;
            const again = call(state, pos, explicit);
            const variable = result.options[0]?.type === 'variable' || result.validFor.test('--');
            const shared = result.options === again.options;
            assert.equal(result.to, undefined);
            assert.equal(result.filter, undefined);
            const serialized = {from: result.from, shared, validity: samples.map(s => result.validFor.test(s))};
            if (variable) return {...serialized, options: result.options.map(option)};
            const first = result.options[0];
            const key = styled ? 'styled' : first?.label.startsWith('@') ? 'atRules' : first?.type ?? 'headless';
            if (!fixed.has(key)) {
                fixed.set(key, result.options);
                emit({fixed: key, options: result.options.map(option)});
            } else {
                // The headless property fallback returns a new empty array.
                assert.equal(fixed.get(key) === result.options, key !== 'headless');
            }
            return {...serialized, fixed: key};
        });
        const {name: node} = syntaxTree(state).resolveInner(pos, -1);
        emit({name, top, lines: lines.map(units), pos, node, results, styled, padding});
    }

    query('property in mid-token', 'a { col|or: red; }');
    query('property recovery as nested tag', 'a { nested| { color: red; } }');
    query('explicit empty block', 'a { | }');
    query('value', 'a { color: re|d; }');
    query('value after colon', 'a { color:| red; }');
    query('argument gap', 'a { width: calc( | 1px); }');
    query('pseudo', 'a:hov|er {}');
    query('empty pseudo', 'a:| {}');
    query('tag', 'ar|ticle {}');
    query('tag inside a media block', '@media screen { ar|ticle {} }');
    query('at keyword', '@cust|om;');
    query('specialized at keyword is not AtKeyword', '@med|ia screen {}');
    query('inside comment surrogate pair', '/*\ud800\r\ud83d|\ude00*/\na { color: red; }');
    query('inside selector surrogate pair', '/*\ud800*/\n\ud83d|\ude00 { color: red; }');
    query('replacement starts after unpaired surrogates and a stored break', '/*\ud800\r\udc00*/\nsec|tion {}');

    const rules = ':root { --Tone: red; --tone: blue; --Tone: cyan; --\ud800: white; --😀: black; }\n'
        + '@media screen { .outer { --inner: red; } }\n';
    query('variable must be a declaration name right before a colon',
        'a { --skip /* comment */: red; --keep: blue; color: var(--unused); color: var(--k|); }');
    query('variable prefix in any block', rules + 'a { color: var(--To|ne); }\nb {--later: red;}');
    query('explicit var argument', rules + 'a { color: var(|); }');
    query('explicit var argument with whitespace', rules + 'a { color: var( | ); }');
    query('single dash in var argument', rules + 'a { color: var(-|); }');
    query('callee matching is case-sensitive', rules + 'a { color: VAR(|); }');
    query('variable inside a surrogate pair', rules + 'a { color: var(--\ud83d|\ude00); }');
    query('variable definition is also a query', 'a { --na|me: red; --after: green; }');
    const short = 'a { --A: red; color: var(--A|); }';
    for (const length of [4096, 4097]) {
        query(`large-tree cutoff at ${length}`, short, {padding: length - 4 - (short.length - 1)});
    }
    query('Styles variables', '--Inline: red;\ncolor: var(|); --After: blue;', {top: 'Styles'});
    query('Styles properties', 'color: red; |', {top: 'Styles'});
    query('root gap', ' | ');

    const inherited = {WebkitTransform: '', ignored: 17}, style = Object.assign(Object.create(inherited),
        {backgroundColor: '', 'background-color': '', cssText: '', cssFloat: '', color: '',
            '--\ud800': '', '--😀': '', zIndex: '', ignoredOwn: null});
    globalThis.document = {body: {style}};
    emit({styleKeys: ['WebkitTransform', 'backgroundColor', 'background-color', 'cssText', 'cssFloat',
        'color', '--\ud800', '--😀', 'zIndex'].map(units)});
    query('style key normalization, ordering and apply', 'a { col|or: red; }', {styled: true});
    query('style snapshot reused in a different state', 'a { | }', {styled: true});

    const slot = new Compartment();
    const pos = 2, start = configure(['article {}'], slot.of(cssLanguage));
    const attach = start.update({effects: slot.reconfigure(css())}).state;
    const repeat = attach.update({effects: slot.reconfigure([css(), css()])}).state;
    const bare = repeat.update({effects: slot.reconfigure(cssLanguage)}).state;
    const detach = bare.update({effects: slot.reconfigure([])}).state;
    emit({lifecycle: [start, attach, repeat, bare, detach, attach].map(state => data(state, pos))});
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
