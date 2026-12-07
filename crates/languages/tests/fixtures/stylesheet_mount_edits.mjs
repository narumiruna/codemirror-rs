// node stylesheet_mount_edits.mjs <pinned archives> > stylesheet_mount_edits.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
const root = mkdtempSync(join(tmpdir(), 'stylesheet-mount-edits-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    const {markdown} = await load('@codemirror/lang-markdown');
    const {html} = await load('@codemirror/lang-html');
    const {angular} = await load('@codemirror/lang-angular');
    const {vue} = await load('@codemirror/lang-vue');
    const {css, cssCompletionSource} = await load('@codemirror/lang-css');
    const {less, lessCompletionSource} = await load('@codemirror/lang-less');
    const {sass, sassCompletionSource} = await load('@codemirror/lang-sass');
    const {EditorState, Text} = await load('@codemirror/state');
    const {ensureSyntaxTree, LanguageSupport, foldable, getIndentation, languageDataProp} = await load('@codemirror/language');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    for (const [dialect, lang, complete, name] of [['css', css(), cssCompletionSource, '--tone'],
        ['css-alt', css(), cssCompletionSource, '--tone'], ['less', less(), lessCompletionSource, '@tone'], ['scss', sass(), sassCompletionSource, '$tone'],
        ['sass', sass({indented: true}), sassCompletionSource, '$tone']]) {
        const parser = dialect === 'css-alt' ? lang.language.parser.configure({props: [
            languageDataProp.add(n => n.isTop ? null : undefined),
        ]}) : lang.language.parser;
        const base = new LanguageSupport(html({nestedLanguages: [{tag: 'style', parser}]}).language, lang.support);
        for (const [host, extensions] of [['markdown', markdown({htmlTagLanguage: base, completeHTMLTags: false})],
            ['html', base], ['angular', angular({base})], ['vue', vue({base})]]) {
        const indented = dialect === 'sass', end = indented ? '' : ';';
        const lines = ['> <style>', host === 'markdown' ? '> /*\ud800\r*/' : '> /*😀*/', '> .box' + (indented ? '' : ' {'),
            `>   ${name}: red${end}`, `>   color: fn(var(${name}))${end}`, '>   height: 2px' + end,
            ...indented ? [] : ['> }'], '> </style>'].map(s => host === 'markdown' ? s : s.slice(2));
        function snapshot(state) {
            const tree = ensureSyntaxTree(state, state.doc.length, 5000), source = state.doc.toString();
            const at = source.lastIndexOf(name) + 3;
            let sheet = tree.resolveInner(at, -1);
            while (!sheet.type.isTop) sheet = sheet.parent;
            assert.equal(sheet.name, 'StyleSheet');
            const nodes = [], probes = [], layout = [];
            let depth = 0;
            sheet.cursor().iterate(n => nodes.push([depth++, n.type.id, n.name, n.from, n.to]), () => depth--);
            for (const pos of [at, (host === 'markdown' ? source.indexOf('>   height') + 1 : source.indexOf('  height')), source.indexOf('height') + 3]) {
                tree.resolveInner(0, 1);
                const active = state.languageDataAt('autocomplete', pos).includes(complete);
                const r = complete(new CompletionContext(state, pos, false));
                probes.push([pos, active, r && [r.from, r.options.map(o => [o.label, o.type])]]);
            }
            for (let i = 1; i <= state.doc.lines; i++) {
                const {from, to} = state.doc.line(i), fold = foldable(state, from, to);
                layout.push([from, to, getIndentation(state, from), fold && [fold.from, fold.to]]);
            }
            return {nodes, probes, layout};
        }
        globalThis.document = {body: {style: {height: '', width: ''}}};
        const initial = EditorState.create({doc: Text.of(lines), extensions});
        const at = initial.doc.toString().indexOf('))');
        const changed = initial.update({changes: {from: at, to: at + 2}}).state;
        const restored = changed.update({changes: {from: at, insert: '))'}}).state;
        const before = snapshot(initial), after = snapshot(changed);
        assert.deepEqual(snapshot(restored), before);
        assert.deepEqual(snapshot(EditorState.create({doc: changed.doc, extensions})), after);
        console.log(JSON.stringify({host, dialect, lines: lines.map(units), at, before, after}));
        }
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
