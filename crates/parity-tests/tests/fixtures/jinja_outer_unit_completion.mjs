// node jinja_outer_unit_completion.mjs <offline-archive-root>
import assert from 'node:assert/strict';
import {appendFileSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'jinja-outer-unit-completion-'));
const units = text => text.split('').map(unit => unit.charCodeAt(0));
const samples = ['', '_x9', '\u00bf', '\u00c0', '😀', '\ud800', '\udfff', '\u2028', '\r', 'a.b', 'a\n'];
try {
    const {load, install} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    appendFileSync(install('@codemirror/autocomplete').url, '\nexport {checkValid};\n');
    const {EditorState, Text} = await load('@codemirror/state');
    const {LanguageSupport, forceParsing, language, syntaxTree} = await load('@codemirror/language');
    const {CompletionContext, checkValid} = await load('@codemirror/autocomplete');
    const {jinjaLanguage, jinjaCompletionSource} = await load('@codemirror/lang-jinja');
    const configured = jinjaLanguage.configure({}, 'configured-jinja');
    const extra = {
        tags: [{label: 'raw', type: 'custom'}, {label: 'tag\ud800', type: 'keyword'}],
        variables: [{label: 'caller', type: 'custom'}, {label: 'expr\udfff', type: 'variable'}],
    };
    const cases = [
        ['tag fragment', ['😀{% fr¦agment %}'], false],
        ['trimmed tag prefix', ['😀{%- ¦fragment -%}'], true],
        ['empty tag', ['{% ¦%}'], true],
        ['unfinished tag', ['{%¦'], true],
        ['unfinished tag with spaces', ['{%  ¦'], true],
        ['unfinished trimmed tag with spaces', ['{%-  ¦'], true],
        ['implicit empty tag', ['{% ¦%}'], false],
        ['tag over stored break', ['{%', ' ¦fragment %}'], true],
        ['supplementary prefix inside variable', ['😀{{ ca\ud83d¦\ude00se }}'], false],
        ['unpaired surrogate before cursor', ['{{ ca\ud800¦se }}'], false],
        ['implicit filter name', ['{{ v | ca¦pital }}'], false],
        ['unfinished filter', ['{{ v |  ¦'], true],
        ['literal suppression', ['{{ "xy¦z" }}'], true],
        ['number suppression', ['{{ 1¦23 }}'], true],
        ['comment suppression', ['{# ca¦se #}'], true],
        ['nested member', ['{{ user.profile.¦name }}'], false],
        ['member path with Unicode units', ['{{ usér.prøfile.¦name }}'], false],
        ['member after subscript', ['{{ user[key].n¦ame }}'], true],
        ['terminal member dot', ['{{ user.profile.¦ }}'], false],
        ['unfinished member after spaces', ['{{ user.profile. ¦'], false],
        ['fallback unit window inside a surrogate pair', ['x' + '😀' + 'x'.repeat(249) + '¦'], false],
        ['fallback starts at stored break', ['hello', 'word¦'], false],
        ['mounted tag does not register the outer source', ['{{ item }}<di¦v>'], true],
    ];
    const catalogs = [];
    function capture(result) {
        if (!result) return null;
        const options = result.options.map(item => [units(item.label), item.type ?? null]);
        const encoded = JSON.stringify(options);
        let catalog = catalogs.indexOf(encoded);
        if (catalog < 0) {
            catalog = catalogs.length;
            catalogs.push(encoded);
        }
        return {from: result.from, to: result.to ?? null, filter: result.filter ?? true, catalog,
            valid: result.validFor instanceof RegExp ? samples.map(word =>
                checkValid(result.validFor, EditorState.create({doc: Text.of([word])}), 0, word.length)) : null};
    }
    const stock = jinjaCompletionSource();
    const rows = [];
    for (const [name, marked, explicit] of cases) {
        let cursor, offset = 0;
        const lines = marked.map(line => {
            const marker = line.indexOf('¦');
            if (marker >= 0) {
                assert.equal(cursor, undefined);
                cursor = offset + marker;
            }
            const text = line.replace('¦', '');
            offset += text.length + 1;
            return text;
        });
        assert(cursor !== undefined);
        const paths = [];
        // Install only the outer completion part of jinja() on a configured parser.
        const source = jinjaCompletionSource({...extra, properties(path, state, context) {
            assert.equal(state, view.state);
            assert.equal(context.pos, cursor);
            assert.equal(context.explicit, explicit);
            paths.push(path.map(units));
            return [{label: path.join('.') + '\ud800', type: 'property'}];
        }});
        const support = new LanguageSupport(configured, configured.data.of({autocomplete: source}));
        const view = {state: EditorState.create({doc: Text.of(lines),
            extensions: [support, EditorState.lineSeparator.of('::')]}),
        dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, view.state.doc.length, 1000));
        const {state} = view;
        const context = () => new CompletionContext(state, cursor, explicit);
        const bare = EditorState.create({doc: state.doc, extensions: [jinjaLanguage]});
        assert.equal(bare.languageDataAt('autocomplete', cursor, -1).length, 0);
        rows.push({name, lines: lines.map(units), cursor, explicit, paths,
            language: state.facet(language).name, node: syntaxTree(state).resolveInner(cursor, -1).name,
            stock: capture(stock(context())),
            registered: state.languageDataAt('autocomplete', cursor, -1).map(fn => capture(fn(context())))});
    }
    console.log(JSON.stringify({samples: samples.map(units), catalogs: catalogs.map(entry => JSON.parse(entry))}));
    for (const row of rows) console.log(JSON.stringify(row));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
