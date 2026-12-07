// node sql_dialect_support.mjs target/cm-reference/archives > sql_dialect_support.json
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const scratch = mkdtempSync(join(tmpdir(),'cm-sql-support-'));
const now = Date.now;
try {
    const {load} = pinnedModules(resolve(process.argv[2]),scratch,{offline:true});
    const sql = await load('@codemirror/lang-sql');
    const {EditorState} = await load('@codemirror/state');
    const {CompletionContext,insertCompletionText} = await load('@codemirror/autocomplete');
    // Complete the initial parse before querying the schema, even on a slow host.
    Date.now = () => 0;
    const table = {};
    for (const [name,d] of Object.entries(sql)) if (d.spec) {
        function hash(s) { return Array.from(s).reduce((h,c) => Math.imul(h ^ c.charCodeAt(0),16777619)>>>0,2166136261); }
        table[name] = ['keywords','types','builtin'].map(k=>hash(d.spec[k] || ''));
    }
    const spec = {keywords:'true  dup sql',types:'dup ty',builtin:'cmd',identifierQuotes:'[', caseInsensitiveIdentifiers:true};
    const dialect = sql.SQLDialect.define(spec), renamed = dialect.configureLanguage({},'reports');
    const names = [dialect,renamed,renamed.configureLanguage({},'')].map(d=>d.language.name);
    const schema = {app:{stock:['ID', 'two words']}};
    const doc = 'sql app.stock.ID';
    const state = EditorState.create({doc,extensions:[sql.sql({dialect:renamed,schema,defaultSchema:'app',defaultTable:'stock',upperCaseKeywords:true,keywordCompletion:(label,type)=>({label:'@'+label,type})})]});
    const [complete,keywords] = state.languageDataAt('autocomplete',0);
    const root = complete(new CompletionContext(state,0,true));
    const child = complete(new CompletionContext(state,doc.length,false));
    const kw = keywords(new CompletionContext(state,0,true));
    const encode = r=>r.options.map(x=>[x.label,x.type,x.apply??null]);
    const item={label:'ID\ud800', type:'property', apply(view, option, from, to) {
        if(option!==item) throw new Error('lost schema item');
        view.dispatch(insertCompletionText(view.state,'chosen',from,to));
    }};
    const source=sql.schemaCompletionSource({dialect:renamed,schema:{stock:[item]}});
    const units=s=>s.split('').map(c=>c.charCodeAt(0));
    const picks=['stock.i','stock.[i]'].map(doc=>{
        const pos=doc.indexOf('i')+1;
        const view={state:EditorState.create({doc,selection:{anchor:pos},extensions:renamed.extension}),dispatch(spec){this.state=this.state.update(spec).state}};
        const result=source(new CompletionContext(view.state,pos,true)), option=result.options[0];
        if(typeof option.apply==='function') option.apply(view,option,result.from,result.to??pos);
        else view.dispatch(insertCompletionText(view.state,option.label,result.from,result.to??pos));
        return [doc,pos,option===item,typeof option.apply==='function',units(option.label),units(view.state.doc.toString())];
    });
    // Keep the original lone-key regression independent of the larger schema matrix.
    const key='x\ud800', keyDoc=`"${key}".`;
    const keyState=EditorState.create({doc:keyDoc,extensions:sql.sql({schema:{[key]:['id']}})});
    const keyResult=keyState.languageDataAt('autocomplete',keyDoc.length)[0](new CompletionContext(keyState,keyDoc.length,true));
    const loneKey=[units(key),units(keyDoc),keyResult.options.map(o=>o.label)];
    assert.deepEqual(loneKey[2],['id']);
    console.log(JSON.stringify({picks,loneKey,table,names,spec,root:encode(root),child:encode(child),kw:encode(kw),shared:child.options.map(o=>root.options.includes(o)), sameSpec:renamed.spec===spec}));
} finally {Date.now = now; rmSync(scratch,{recursive:true,force:true});}
