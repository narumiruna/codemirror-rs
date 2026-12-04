// node stylesheet_completion_utf16.mjs <local npm archives> > stylesheet_completion_utf16.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'stylesheet-completion-'));
const emit = row => console.log(JSON.stringify(row));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
const samples = ['', 'foo', '-x', '_2-x', '-', '--', '---', '--Ab_9-', '@Tone', '$Tone', '$', '@',
    '--é', '--😀', '--\ud800', 'a.', 'a\n', '--\r', 'x\u2028'];

try {
    const {load, pins, installed} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    const {css, cssCompletionSource} = await load('@codemirror/lang-css');
    const {less, lessCompletionSource} = await load('@codemirror/lang-less');
    const {sass, sassCompletionSource} = await load('@codemirror/lang-sass');
    const {Compartment, EditorState, Text} = await load('@codemirror/state');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {forceParsing, syntaxTree} = await load('@codemirror/language');
    emit({pins: Array.from(installed.keys()).sort().map(name => {
        const {version, integrity} = pins.get(name);
        return [name, version, integrity];
    }), samples: samples.map(units)});

    const supports = {css, less, scss: sass, indented: () => sass({indented: true})};
    const sources = {css: cssCompletionSource, less: lessCompletionSource,
        scss: sassCompletionSource, indented: sassCompletionSource};
    assert.equal(new Set(Object.values(sources)).size, 3);
    function configure(lines, extension) {
        const state = EditorState.create({doc: Text.of(lines),
            extensions: [EditorState.lineSeparator.of('|'), extension]});
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, state.doc.length, 5000));
        return view.state;
    }
    function count(state, pos, dialect) {
        const active = state.languageDataAt('autocomplete', pos);
        assert(active.every(source => source === sources[dialect]));
        return active.length;
    }
    const option = ({label, type, apply}) => [units(label), type, apply === undefined ? null : units(apply)];
    const fixed = new Map();
    function query(dialect, name, marked, {top = 'StyleSheet', padding = 0, styled = false} = {}) {
        let pos = marked.indexOf('|');
        assert(pos >= 0 && pos === marked.lastIndexOf('|'));
        const lines = marked.replace('|', '').split('\n');
        const input = lines.slice();
        if (padding) {
            input[0] = '/*' + 'x'.repeat(padding) + '*/' + input[0];
            pos += padding + 4;
        }
        const support = supports[dialect]();
        const extension = top === 'Styles' ? [support.language.configure({top}), support.support] : support;
        const state = configure(input, extension);
        assert.equal(count(state, pos, dialect), 1);
        const source = sources[dialect];
        const results = [false, true].map(explicit => {
            const run = () => source(new CompletionContext(state, pos, explicit));
            const result = run();
            if (!result) return null;
            assert.equal(result.to, undefined);
            assert.equal(result.filter, undefined);
            const shared = result.options === run().options;
            const serialized = {from: result.from, shared, validity: samples.map(s => result.validFor.test(s))};
            if (result.validFor.test('--')) return {...serialized, options: result.options.map(option)};
            const first = result.options[0];
            const key = first?.label.startsWith('@') ? 'atRules' : first?.type ?? 'headless';
            if (!fixed.has(key)) {
                fixed.set(key, result.options);
                emit({fixed: key, options: result.options.map(option)});
            } else {
                assert.equal(fixed.get(key) === result.options, key !== 'headless', `${dialect}: ${name}`);
            }
            return {...serialized, fixed: key};
        });
        const {name: node} = syntaxTree(state).resolveInner(pos, -1);
        emit({dialect, name, lines: lines.map(units), pos, node, top, padding, styled, results});
    }

    const lessVars = '/*\ud800\r\udc00*/\n@Tone: red; @tone: blue; @Tone: cyan; --Custom: black; '
        + '@skip /* comment */: white;\n';
    query('less', 'AtKeyword is a variable use', lessVars + 'a { color: @To|ne; }\n@later: red;');
    query('less', 'Less query on a VariableName', lessVars + 'a { color: var(--Cus|tom); }');
    query('less', 'Less callee is not named Callee', lessVars + 'a { color: var( | ); }');
    query('less', 'specialized at rule is not a variable', '@med|ia screen {}');
    query('less', 'headless property options', 'a { co|lor: red; }');
    query('less', 'value after colon', 'a { color:| red; }');
    query('less', 'pseudo name', 'a:hov|er {}');
    query('less', 'tag after stored break and lone surrogates', '/*\ud800\r\udc00*/\nsec|tion {}');

    const scssVars = '/*\ud800\r\udc00*/\n$Tone: red; $tone: blue; $Tone: cyan; '
        + '$skip /* comment */: white; a { --\ud800: pink; --😀: green; }\n';
    query('scss', 'SassVariableName is a variable use',
        scssVars + 'a { --Custom: red; color: $To|ne; }\n$later: red;');
    query('scss', 'query inside a variable surrogate pair', scssVars + 'a { color: var(--\ud83d|\ude00); }');
    query('scss', 'query on a CSS VariableName', scssVars + 'a { --Custom: red; color: var(--Cus|tom); }');
    query('scss', 'explicit var argument', scssVars + 'a { color: var(|); }');
    query('scss', 'var matching is case-sensitive', scssVars + 'a { color: VAR(|); }');
    query('scss', 'value in an argument', 'a { width: calc( | 1px); }');
    query('scss', 'tag in nested block uses properties', 'a { ne|sted {} }');
    query('scss', 'source can return at-rule keywords', '@cust|om screen {}');
    query('scss', 'query inside a comment surrogate pair', '/*\ud800\r\ud83d|\ude00*/\na { color: red; }');
    query('scss', 'configured Styles top with variables', '$Tone: red; color: $To|ne;', {top: 'Styles'});

    query('indented', 'variable in indented block', '$Tone: red\na\n  --Custom: blue\n  color: $To|ne\n');
    query('indented', 'value in indented block', 'a\n  color: re|d\n');
    query('indented', 'pseudo in indented block', 'a\n  &:hov|er\n    color: red\n');
    query('indented', 'tag in indented sheet', 'ar|ticle\n  color: red\n');
    query('indented', 'at rule is not a Sass variable', '@med|ia screen\n  a\n    color: red\n');

    for (const [dialect, marked] of [
        ['less', '@Tone: red; a { color: @To|ne; }'],
        ['scss', '$Tone: red; a { color: $To|ne; }'],
        ['indented', '$Tone: red\na\n  color: $To|ne\n'],
    ]) {
        for (const length of [4096, 4097]) {
            query(dialect, `large-tree cutoff at ${length}`, marked, {padding: length - 4 - (marked.length - 1)});
        }
    }

    query('css', 'cross-source values', 'a { color: re|d; }');
    query('css', 'cross-source pseudos', 'a:hov|er {}');
    query('css', 'cross-source tags', 'ar|ticle {}');
    query('css', 'cross-source at rules', '@cust|om;');

    const inherited = {WebkitTransform: '', ignored: 17};
    globalThis.document = {body: {style: Object.assign(Object.create(inherited),
        {backgroundColor: '', 'background-color': '', cssText: '', cssFloat: '', color: '',
            '--\ud800': '', '--😀': '', zIndex: '', ignoredOwn: null})}};
    emit({styleKeys: ['WebkitTransform', 'backgroundColor', 'background-color', 'cssText', 'cssFloat',
        'color', '--\ud800', '--😀', 'zIndex'].map(units)});
    for (const dialect of ['css', 'less', 'scss', 'indented']) {
        query(dialect, 'configured property options',
            dialect === 'indented' ? 'a\n  co|lor: red\n' : 'a { co|lor: red; }', {styled: true});
    }
    query('scss', 'explicit Styles properties', 'color: red; | ', {top: 'Styles', styled: true});

    for (const dialect of ['less', 'scss', 'indented']) {
        const bundle = supports[dialect];
        const slot = new Compartment(), {language, support} = bundle();
        const pos = 2, start = configure(['article {}'], slot.of(language));
        const reconfigure = (state, extensions) => state.update({effects: slot.reconfigure(extensions)}).state;
        const attached = reconfigure(start, bundle());
        const repeated = reconfigure(attached, [bundle(), bundle()]);
        const bare = reconfigure(repeated, language);
        const noParser = reconfigure(bare, support);
        emit({dialect, lifecycle: [start, attached, repeated, bare, noParser, attached]
            .map(state => count(state, pos, dialect))});
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
