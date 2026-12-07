// node sql_exact_dialect.mjs <offline archive root>
import assert from 'node:assert/strict';
import {mkdtempSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join,resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const dir=mkdtempSync(join(tmpdir(),'sql-exact-'));
try {
    const {load}=pinnedModules(resolve(process.argv[2]),dir,{offline:true});
    const {SQLDialect,StandardSQL,sql}=await load('@codemirror/lang-sql');
    const {NodeProp,TreeFragment}=await load('@lezer/common');
    const {Compartment,EditorState,Transaction}=await load('@codemirror/state');
    const {syntaxTree,Language,syntaxParserRunning}=await load('@codemirror/language');
    const {CompletionContext,insertCompletionText}=await load('@codemirror/autocomplete');
    const units=s=>s.split('').map(c=>c.charCodeAt(0));
    const H='\ud800', L='\udc00', q='\ud801';
    const spec=JSON.parse(JSON.stringify({keywords:`z${H} z${L} z${H+L} z� ß${L} 9 1 cmd k`,types:`ty ${H} z${L}`,builtin:`fn ${L} z${H}`,operatorChars:H+'+',specialVar:L+'@',identifierQuotes:q+'['}));
    const prop=new NodeProp();
    const base=SQLDialect.define(spec), lang=base.configureLanguage({bufferLength:32,props:[prop.add({Identifier:7,QuotedIdentifier:9})]},'units');
    const parser=lang.language.parser;
    const rows=t=>{const a=[];t.iterate({enter:n=>a.push([n.name,n.from,n.to,n.type.prop(prop)??0])});return a};
    // idName only strips the four stock quote characters. A custom delimiter stays in the lookup key.
    const schema={[`${q}x${L}${q}`]:['Upper name']};
    const doc=`cmd ty fn k ${H+L} ${H}+ ${L}${L}v ${q}x${L}${q}.i`;
    const calls=[],shared={label:'shared',apply(view,option,from,to){
        assert.equal(option,shared);
        view.dispatch(insertCompletionText(view.state,'pick'+L,from,to));
    }};
    const slot=new Compartment();
    Date.now=()=>0;
    const support=sql({dialect:lang,schema,upperCaseKeywords:true,keywordCompletion(label,kind){calls.push([units(label),kind]);return label.startsWith('Z')?shared:{label,type:kind}}});
    const state=EditorState.create({doc,extensions:slot.of(support)});
    const [ss,kw]=state.languageDataAt('autocomplete',0);
    const query=(source,pos)=>source(new CompletionContext(state,pos,true));
    const options=query(kw,0).options;
    const keyword=options.map((o,i)=>[units(o.label),o===shared,o===query(kw,0).options[i]]);
    const r=query(kw,0),picked=r.options.find(o=>o===shared);
    const picker={state,dispatch(spec){this.state=this.state.update(spec).state}};
    picked.apply(picker,picked,r.from,r.to??0);
    const pick=units(picker.state.doc.toString());
    const child=query(ss,doc.length);
    const replaced=state.update({effects:slot.reconfigure(sql())}).state;
    const long='('.concat(('k '+q+'x'+q+' ').repeat(40),');');
    const donor=parser.parse(long), recipient=StandardSQL.language.parser.configure({bufferLength:32}).parse(long,TreeFragment.addTree(donor));
    const leaf=(t,p)=>{let n=t.resolve(p,1);return [n.name,n.from,n.to,n.type.prop(prop)??0]};
    function objectAt(t,p){const n=t.resolve(p,1);return n.tree||n.context.buffer;}
    const donorSamples=[1,3,30,72,120,long.length-4].map(p=>[p,leaf(donor,p),leaf(recipient,p),objectAt(donor,p)===objectAt(recipient,p)]);
    const {parser:jsonParser}=await load('@lezer/json');
    const jsonTree=jsonParser.parse(doc), foreign=[];
    const withWrap=parser.configure({wrap(p,_input,fr){foreign.push(fr.map(f=>[f.tree===jsonTree,f.from,f.to]));return p}});
    foreign.push(rows(withWrap.parse(doc,TreeFragment.addTree(jsonTree))));
    const {markdown}=await load('@codemirror/lang-markdown');
    const prefix='head\n\n> ```units\n> ';
    let fenced=EditorState.create({doc:prefix+doc+'\n> ```',extensions:[markdown({codeLanguages:()=>lang.language}),support.support]});
    const mounted=[];
    for(const shift of [0,1]){
        if(shift) fenced=fenced.update({changes:{from:0,insert:'!'}}).state;
        const pos=prefix.length+doc.length+shift;
        const local=fenced.languageDataAt('autocomplete',pos);
        const r=local[0](new CompletionContext(fenced,pos,true));
        mounted.push([local[0]===ss,local[1]===kw,fenced.languageDataAt('autocomplete',1).includes(ss),r.from,r.options.map(o=>[units(o.label),units(o.apply)])]);
    }
    const exact={mounted,pick,foreign,spec:Object.fromEntries(Object.entries(spec).map(([k,v])=>[k,units(v)])),doc:units(doc),raw:rows(parser.parse(doc)),installed:rows(syntaxTree(state)),replaced:rows(syntaxTree(replaced)),calls,keyword,child:[child.from,child.options.map(o=>[units(o.label),units(o.apply)])],donorSamples};
    // Date.now starts at zero. The first N incomplete advances fit in 20 ms.
    const schedule=[];
    const data='/*😀*/ k;\n'.repeat(550);
    const snap=s=>{let hash=2166136261;syntaxTree(s).iterate({enter(n){for(const x of [n.type.id,n.from,n.to,+!n.node.tree])hash=Math.imul(hash^x,16777619)}});return [s.field(Language.state).context.treeLen,syntaxTree(s).length,hash>>>0]};
    for(const n of [1,3,16,1200,10000]){
        let i=0;Date.now=()=>i++<n?0:21;
        const s=EditorState.create({doc:data,extensions:sql({dialect:lang})});
        const initial=snap(s);
        i=0;const edited=s.update({changes:{from:0,insert:'x'},annotations:Transaction.time.of(0)}).state;
        schedule.push([n,initial,snap(edited)]);
    }
    Date.now=()=>0;
    const starts=[];
    const early=lang.configureLanguage({wrap(inner,_input,fr){starts.push(fr.map(f=>[f.from,f.to,f.openEnd]));if(starts.length===1)inner.stopAt(17);return inner}});
    const earlyStop=snap(EditorState.create({doc:data,extensions:sql({dialect:early})}));
    let now=0;Date.now=()=>now;
    const timers=new Map();let id=0;
    globalThis.setTimeout=fn=>{timers.set(++id,fn);return id};globalThis.clearTimeout=k=>timers.delete(k);
    const view={state:EditorState.create({doc:data,extensions:sql({dialect:lang})}),hasFocus:true,viewport:{from:0,to:3500},plugin(def){return this.worker??=def.create(this)},dispatch(spec){const tr=this.state.update({...spec,annotations:Transaction.time.of(0)});this.state=tr.state;this.worker.update({view:this,docChanged:tr.docChanged,selectionSet:!!tr.selection})}};
    assert(syntaxParserRunning(view));view.worker.update({view,docChanged:false,selectionSet:false});
    const wakes=[];
    for(const ticks of [3,12,Infinity,Infinity]){
        let samples=0;Date.now=()=>{if(++samples===ticks)now+=101;return now};
        assert.equal(timers.size,1);const [[k,fn]]=timers;timers.delete(k);fn();wakes.push([samples,snap(view.state)]);
    }
    view.worker.destroy();
    const interrupts=[];
    for(const debit of [101,3001]) {
        Date.now=()=>0;
        view.state=EditorState.create({doc:data,extensions:sql({dialect:lang})});
        view.worker=null;view.viewport={from:0,to:200};
        assert(syntaxParserRunning(view));view.worker.update({view,docChanged:false,selectionSet:false});
        let samples=0;Date.now=()=>++samples<260?0:debit;
        const [[k,fn]]=timers;timers.delete(k);fn();const paused=snap(view.state), pending=syntaxParserRunning(view);
        Date.now=()=>debit;view.dispatch({changes:{from:data.length,insert:';'}});
        interrupts.push([debit,paused,snap(view.state),pending]);view.worker.destroy();
    }
    console.log(JSON.stringify({exact,schedule,wakes,interrupts,earlyStop,starts}));
} finally {rmSync(dir,{recursive:true,force:true})}
