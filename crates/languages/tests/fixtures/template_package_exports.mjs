// node template_package_exports.mjs target/cm-reference/archives > template_package_exports.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'template-exports-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch, {offline:true});
    const {EditorState, Compartment} = await load('@codemirror/state');
    const {ensureSyntaxTree} = await load('@codemirror/language');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {htmlLanguage, html} = await load('@codemirror/lang-html');
    const {javascript} = await load('@codemirror/lang-javascript');
    const {NodeProp} = await load('@lezer/common');
    const jinja = await load('@codemirror/lang-jinja'), liquid = await load('@codemirror/lang-liquid');
    assert.notEqual(jinja.closePercentBrace, liquid.closePercentBrace);
    for (const kind of ['angular','vue','jinja','liquid','php']) {
        const api = await load('@codemirror/lang-' + kind);
        const template = kind === 'jinja' || kind === 'liquid';
        assert.deepEqual(Object.keys(api).sort(), [kind,kind+'Language',...(template ? ['closePercentBrace', kind+'CompletionSource'] : [])].sort());
        const slot = new Compartment(), bare = api[kind+'Language'], stock = api[kind]();
        const doc = '<p>{{ x }}</p><script>f(1)</script>';
        const extra = htmlLanguage.data.of({closeBrackets:{brackets:['user']}});
        let state = EditorState.create({doc, extensions:[slot.of(bare),extra]});
        const tree = s => ensureSyntaxTree(s,s.doc.length,5000);
        const snapshot = s => ({root:tree(s).type.name, overlay:!!tree(s).prop(NodeProp.mounted),
            brackets:s.languageDataAt('closeBrackets',1).map(x=>x.brackets ?? null),
            indent:s.languageDataAt('indentOnInput',1).length, sources:s.languageDataAt('autocomplete',1).length});
        const stages = [];
        for (const ext of [bare,stock,api[kind](),bare]) {
            const next = state.update({effects:slot.reconfigure(ext)}).state;
            stages.push({...snapshot(next), same:tree(state) === tree(next)});
            state = next;
        }
        const base = html({nestedAttributes:[{name:'test', parser:javascript().language.parser}]});
        const config = kind === 'php' ? {baseLanguage:base.language} : {base};
        const configured = api[kind](config), start = EditorState.create({doc,extensions:slot.of(configured)});
        const sameBase = tree(start) === tree(start.update({effects:slot.reconfigure(api[kind](config))}).state);
        const plainHtml = html();
        const explicitBase = api[kind](kind==='php' ? {baseLanguage:plainHtml.language} : {base:plainHtml});
        const explicitStock = tree(state) === tree(state.update({effects:slot.reconfigure(explicitBase)}).state);
        const double = EditorState.create({doc,extensions:[stock,api[kind]()]});
        const at = template ? doc.indexOf('x')+1 : 1;
        const sources = double.languageDataAt('autocomplete',at);
        const repeated = {at,count:sources.length,unique:new Set(sources).size,
            html:double.languageDataAt('autocomplete',1).length};
        console.log(JSON.stringify({kind, doc, stages, sameBase, repeated, explicitStock}));
        if (template) {
            const source = api[kind+'CompletionSource']({variables:[{label:'mine'}]});
            for (const [host,doc,at] of [['none','ab😀c',5],['none','!',1],['js','object.ab',9],['js','42',2],['js','let name',8]]) {
                const s = EditorState.create({doc,extensions:host === 'js' ? javascript() : []});
                const query = explicit => {const r = source(new CompletionContext(s,at,explicit)); return r ? [r.from,r.options[0].label,r.options.length] : null;};
                console.log(JSON.stringify({kind,host,doc,at,implicit:query(false),explicit:query(true)}));
            }
        }
    }
} finally { rmSync(scratch, {recursive:true,force:true}); }
