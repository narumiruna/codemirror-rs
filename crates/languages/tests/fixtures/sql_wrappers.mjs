// node sql_wrappers.mjs target/cm-reference/archives > sql_wrappers.json
import {mkdtempSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join,resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const dir=mkdtempSync(join(tmpdir(),'sql-wrapper-'));
try {
 const {load}=pinnedModules(resolve(process.argv[2]),dir,{offline:true});
 const {StandardSQL:stock}=await load('@codemirror/lang-sql');
 const {EditorState}=await load('@codemirror/state');
 const {syntaxTree}=await load('@codemirror/language');
 const doc='select x; select y;', cases=[];
 function rows(t){let r=[];t.iterate({enter(n){r.push([n.name,n.from,n.to]);}});return r;}
 for (const ranges of [[{from:0,to:doc.length}],[{from:2,to:7},{from:10,to:19}]]) {
  const events=[], full=ranges.length===1;
  const inner=stock.configureLanguage({wrap(p,input,fr,r){events.push(['inner',p.parsedPos,r.length,fr.length,input.read(0,6)]);p.stopAt(full?6:11);return p;}});
  const both=inner.configureLanguage({wrap(p){events.push(['outer',p.stoppedAt]);let wait=true;return {get parsedPos(){return p.parsedPos},get stoppedAt(){return p.stoppedAt},stopAt(n){p.stopAt(n)},advance(){if(wait){wait=false;return null;}return p.advance()}}}});
  const tree=both.language.parser.parse(doc,[],ranges);
  const expected=rows(tree);
  cases.push({full,events:events.slice(),expected,len:tree.length,host:full?rows(syntaxTree(EditorState.create({doc,extensions:both.extension}))):null});
 }
 const replace=stock.configureLanguage({strict:true,wrap(inner){return {advance(){return stock.language.parser.parse('')},get parsedPos(){return inner.parsedPos},stopAt(n){inner.stopAt(n)},get stoppedAt(){return inner.stoppedAt}}}});
 cases.push({replacement:rows(replace.language.parser.parse('select ('))});
 const {TreeFragment}=await load('@lezer/common');
 const source='select '+'x '.repeat(2200)+';', pos=2000;
 const frData=[];
 const swap=stock.configureLanguage({wrap(inner,input,fr){frData.push(fr.map(f=>[f.from,f.to,f.offset,f.openStart,f.openEnd]));return !fr.length?inner:{advance(){return stock.language.parser.parse('')},get parsedPos(){return 0},get stoppedAt(){return null},stopAt(){}};}});
 const original=swap.language.parser.parse(source), fr=TreeFragment.applyChanges(TreeFragment.addTree(original),[{fromA:pos,toA:pos,fromB:pos,toB:pos+1}]);
 const edited=swap.language.parser.parse(source.slice(0,pos)+' '+source.slice(pos),fr);
 cases.push({fragments:frData,edited:rows(edited)});
 const {ContextTracker,ExternalTokenizer}=await load('@lezer/lr');
 const parser=stock.language.parser, from=parser.tokenizers.find(t=>t instanceof ExternalTokenizer);
 const external=new ExternalTokenizer((input,stack)=>{const c=input.next;if(c===97||c===98||c===0xd800){input.advance();input.acceptToken(c===97?20:c===98&&stack.context?21:18)}},{contextual:true});
 const tracker=new ContextTracker({start:false,shift:(c,t)=>c||t===20,strict:false});
 const tokens=stock.configureLanguage({tokenizers:[{from,to:external}]});
 const ctx=tokens.configureLanguage({contextTracker:tracker});
 const stale=ctx.configureLanguage({tokenizers:[{from,to:new ExternalTokenizer(()=>{})}]});
 const val='a b \ud800';
 cases.push({customTokens:rows(tokens.language.parser.parse(val)),context:rows(ctx.language.parser.parse(val)),stale:rows(stale.language.parser.parse(val)),host:rows(syntaxTree(EditorState.create({doc:val,extensions:ctx.extension}))),inert:rows(stock.configureLanguage({dialect:'made-up',specializers:[{from:()=>0,to:()=>2}]}).language.parser.parse(val))});
 console.log(JSON.stringify(cases));
} finally {rmSync(dir,{recursive:true,force:true})}
