// node template_mounted_publication.mjs target/cm-reference/archives > template_mounted_publication.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const scratch = mkdtempSync(join(tmpdir(),'template-publication-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]),scratch,{offline:true});
    const {EditorState} = await load('@codemirror/state');
    const {ensureSyntaxTree,forceParsing,syntaxTree,syntaxTreeAvailable} = await load('@codemirror/language');
    const {NodeProp,IterMode} = await load('@lezer/common');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    async function completions(state, at) {
        const result = [];
        for (const source of state.languageDataAt('autocomplete',at)) {
            const found = await source(new CompletionContext(state,at,true));
            result.push(found && [found.from,found.options.length,found.options.some(o=>o.label==='n')]);
        }
        return result;
    }
    const {html,htmlLanguage} = await load('@codemirror/lang-html');
    const {javascriptLanguage:js} = await load('@codemirror/lang-javascript');
    const {jsonLanguage:json} = await load('@codemirror/lang-json');
    const base = html({nestedLanguages:[{tag:'script',attrs:a=>a.probe==='y',parser:json.configure({strict:true}).parser}]});
    Date.now = () => 1;
    function layers(tree, offset=0, result=[]) {
        result.push([tree.type.name,offset,offset+tree.length]);
        tree.iterate({mode:IterMode.IgnoreMounts,enter(n){
            const m=n.tree?.prop(NodeProp.mounted);
            if(m) layers(m.tree,offset+n.from+(m.overlay?.[0].from || 0),result);
        }});
        return result;
    }
    for (const kind of ['angular','vue','jinja','liquid','php']) {
        const api = await load('@codemirror/lang-'+kind);
        for(const configured of [false,true]) {
            const support = api[kind](configured ? kind==='php' ? {baseLanguage:base.language} : {base} : {});
            const head = '<!--😀' + '.'.repeat(3100) + '-->';
            const tail = '<script probe="y">' + (configured ? '[1,2]' : 'let n = 2;') + '</script>';
            const doc = head + tail, at = doc.lastIndexOf('2');
            const extensions = [support, htmlLanguage.data.of({probe:'H'}), js.data.of({probe:'J'}),json.data.of({probe:'Q'})];
            const s = EditorState.create({doc,extensions});
            assert(syntaxTreeAvailable(s,3000) && !syntaxTreeAvailable(s,3001));
            const early = layers(syntaxTree(s)), before = s.languageDataAt('probe',at)[0] ?? '-';
            const sourcesBefore = await completions(s,at);
            const full = layers(ensureSyntaxTree(s,doc.length,5000));
            assert.equal(s.languageDataAt('probe',at)[0] ?? '-',before);
            const view = {state:s, dispatch(spec){this.state=this.state.update(spec).state;}};
            assert(forceParsing(view,doc.length,5000));
            const after = view.state.languageDataAt('probe',at)[0];
            assert.equal(after,configured?'Q':'J');
            const sourcesAfter = await completions(view.state,at);
            let error;
            if(configured) {
                // Invalid JSON is past both the viewport and the HTML opener.
                const bad = EditorState.create({doc,extensions}).update({changes:{from:at,to:at+1,insert:'!'}}).state;
                assert(syntaxTreeAvailable(bad,3000));
                assert.throws(()=>ensureSyntaxTree(bad,doc.length,5000),e => {
                    error = Number(/at (\d+)/.exec(e.message)?.[1]); return error === at;
                });
            }
            let prefixSides;
            if (!configured && (kind==='angular' || kind==='vue')) {
                const prefix = 'ab{{n}}';
                const partial = EditorState.create({doc:prefix+doc,extensions});
                prefixSides = Array.from({length:prefix.length+1}, (_,i) =>
                    [-2,-1,0,1,2,4].map(side=>partial.languageDataAt('probe',i,side)[0] ?? '-').join(''));
            }
            let crossingScript;
            if (!configured) {
                const doc = '<script>' + 'x;'.repeat(1700) + '</script>';
                const partial = EditorState.create({doc,extensions});
                crossingScript = {layers:layers(syntaxTree(partial)), data:[2999,3000,3001,3200,3407,3408].map(i=>partial.languageDataAt('probe',i)[0] ?? '-')};
            }
            console.log(JSON.stringify({kind,configured,tail,at,before,after,sourcesBefore,sourcesAfter,early,full,error,prefixSides,crossingScript}));
        }
    }
} finally { rmSync(scratch,{recursive:true,force:true}); }
