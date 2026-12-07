// node crates/languages/tests/fixtures/json_physical.mjs target/cm-reference/archives
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'json-physical-'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), scratch, {offline:true});
    const pkg = await load('@codemirror/lang-json');
    assert.deepEqual(Object.keys(pkg), ['json','jsonLanguage','jsonParseLinter']);
    for (const [p,v] of Object.entries({'@codemirror/lang-json':'6.0.2','@lezer/json':'1.0.3','@lezer/lr':'1.4.13','@lezer/common':'1.5.7'})) assert.equal(pins.get(p).version, v);
    const {json,jsonLanguage} = pkg, {Tree,TreeFragment,NodeProp,IterMode} = await load('@lezer/common');
    assert.equal(json().language,jsonLanguage); assert.deepEqual(json().support,[]); assert.notEqual(json(),json());
    const {markdown} = await load('@codemirror/lang-markdown');
    const {EditorState} = await load('@codemirror/state');
    const {Language,ParseContext,syntaxTree,syntaxTreeAvailable,ensureSyntaxTree} = await load('@codemirror/language');
    Date.now = () => 1000;
    const sum = rows => {let hash=2166136261; for (const row of rows) for (const n of row) hash = Math.imul(hash ^ n,16777619); return [rows.length,hash>>>0];};
    function record(tree,history) {
        const named=[], layout=[], words=[], errors=[], objects=[];
        let depth=0;
        tree.iterate({enter(n){ named.push([depth++,n.type.id,n.from,n.to,+!n.tree]); if(n.type.isError) errors.push([n.from,n.to]); },leave(){depth--;}});
        function walk(t,d,start) {
            objects.push(t); layout.push([d,t instanceof Tree?t.type.id:-1,start,start+t.length,t instanceof Tree?t.prop(NodeProp.lookAhead)??0:0]);
            if (t instanceof Tree) t.children.forEach((c,i)=>walk(c,d+1,start+t.positions[i]));
            else for(let i=0;i<t.buffer.length;i+=4) words.push(t.buffer.slice(i,i+4));
        }
        walk(tree,0,0);
        const shares=history.map(h=>sum(objects.flatMap((o,i)=>h.has(o)?[[i,h.get(o)]]:[])));
        const exclusive=history.map((h,j)=>objects.filter(o=>h.has(o)&&!history.some((r,k)=>j!==k&&r.has(o))).length);
        history.push(new Map(objects.map((o,i)=>[o,i])));
        return {end:tree.length,named:sum(named),layout:sum(layout),words:sum(words),errors,shares,exclusive};
    }
    const item='[{"q":['+'12,34,'.repeat(190)+'7]}, {"x":3}],';
    for (const mode of ['job','recovery','attachment','markdown']) {
        const md=mode==='markdown', attached=md||mode==='attachment';
        const sep=md?'\n> ':'\n';
        let doc=(md?'head\n\n> ```json\n> ':'')+'['+sep+(item+sep).repeat(19)+'null]'+(md?'\n> ```\n':'');
        if(mode==='recovery') doc=doc.replace('"x":3','"x":3,');
        const original=doc, gapAt=doc.indexOf(item,5000)+item.indexOf('34,');
        const ranged=mode==='job', hole=ranged?'HOST!':'';
        doc=doc.slice(0,gapAt)+hole+doc.slice(gapAt);
        let seam=gapAt, fragments=[], state=attached?EditorState.create({doc,extensions:md?markdown({codeLanguages:()=>jsonLanguage}):json()}):null;
        const retained=[],rows=[],history=[];
        const read=s=>{
            if (!md) return syntaxTree(s);
            let tree; syntaxTree(s).iterate({mode:IterMode.IgnoreMounts,enter(n){if(n.name==='FencedCode')tree=n.tree?.prop(NodeProp.mounted)?.tree;}});
            assert(tree); return tree;
        };
        const field=()=>state.field(Language.state);
        const plans=attached?[
            ['initial',null,null],['scroll-edit',13500,['12,34',8500,'81']],['ensure',doc.length,null],
            ['edit',null,['12,34',610,'77']],['edit',null,['12,34',17000,'55']],
        ]:[['initial',null,null],['edit',14500,['12,34',8600,'777']],['edit',5100,['12,34',2800,'8']],['edit',3000,['12,34',1250,'99']],['finish',null,null]];
        for (let [action,target,edit] of plans) {
            if (action==='scroll-edit') field().context.updateViewport({from:0,to:target});
            let change=null;
            if (edit) {
                const [find,base,insert]=edit, a=doc.indexOf(find,base), n=2; assert(a>=0);
                change=[a,n,insert]; doc=doc.slice(0,a)+insert+doc.slice(a+n);
                if(a<seam) seam+=insert.length-n;
                if(attached) state=state.update({changes:{from:a,to:a+n,insert}}).state;
                else fragments=TreeFragment.applyChanges(fragments,[{fromA:a,toA:a+n,fromB:a,toB:a+insert.length}]);
            }
            let tree,coverage,ranges;
            if(attached) {
                if(action==='ensure') {
                    const before=read(state), cx=field().context;
                    assert(cx.work(1e6,doc.length)); assert.equal(read(state),before);
                    state=state.update({effects:Language.setState.of(new (field().constructor)(cx))}).state;
                }
                tree=read(state); coverage=field().context.treeLen;
                retained.push([state,tree]);
            } else {
                ranges=ranged?[{from:0,to:seam},{from:seam+hole.length,to:doc.length}]:[{from:0,to:doc.length}];
                const job=jsonLanguage.parser.startParse(doc,fragments,ranges);
                if(target!==null) job.stopAt(target);
                while(!(tree=job.advance())){}
                fragments=TreeFragment.addTree(tree,fragments,target!==null); coverage=target??doc.length;
            }
            rows.push({action,target,change,coverage,ranges:ranges?.map(r=>[r.from,r.to]),...record(tree,history)});
        }
        assert(retained.every(([s,t])=>read(s)===t));
        if(!attached) assert(rows.at(-1).exclusive.filter(n=>n>0).length>=3,JSON.stringify(rows.map(r=>r.exclusive)));
        console.log(JSON.stringify({mode,item,originalLength:original.length,gapAt,hole,rows}));
    }
    {
        const doc='[{"v":['+'12,34,'.repeat(950)+'?]},{"q":1}]', rows=[], history=[];
        const seed=jsonLanguage.parser.parse(doc), fragments=TreeFragment.addTree(seed);
        const strict=jsonLanguage.parser.configure({strict:true});
        rows.push(record(seed,history));
        rows.push(record(strict.parse(doc,fragments),history));
        const append=[{fromA:doc.length,toA:doc.length,fromB:doc.length,toB:doc.length+1}];
        const fail=(doc,fragments,parser=strict)=>{try{parser.parse(doc,fragments);assert.fail('expected live syntax error');}catch(error){const match=/^No parse at (\d+)$/.exec(error.message);assert(match);return +match[1];}};
        const cold=fail(doc,[]), edited=fail(doc+' ',TreeFragment.applyChanges(fragments,append));
        assert.equal(cold,edited);assert(rows[1].shares[0][0]>0);
        const marker=new NodeProp(), withRows=accept=>strict.configure({props:[marker.add(t=>accept(t)?1:undefined)]});
        const different=fail(doc,fragments,withRows(()=>true));
        const probe=tree=>{const r=[];tree.iterate({enter(n){r.push([n.type.id,n.from,n.to,n.type.prop(marker)??0]);}});return sum(r);};
        const configs=[];
        for(const name of ['Array','Object','Number']) {
            const next=withRows(t=>t.name===name).parse(doc,fragments);
            const chain=[history[0]], first=record(next,chain);
            const again=strict.parse(doc,TreeFragment.addTree(next));
            configs.push({name,props:probe(next),...first,second:{props:probe(again),...record(again,chain)}});
        }
        const at=doc.indexOf('?');const opened=TreeFragment.applyChanges(fragments,[{fromA:at,toA:at+1,fromB:at,toB:at+1}]);
        const interior=fail(doc.slice(0,at)+'!'+doc.slice(at+1),opened);
        console.log(JSON.stringify({mode:'cross-mode',rows,cold,edited,different,interior,configs}));
    }
    {
        const doc='[\n'+(item+'\n').repeat(19)+'null]';
        let stripped=0;
        const base=EditorState.create({doc,extensions:[json(),EditorState.transactionFilter.of(tr=>{
            if(tr.effects.some(e=>e.is(Language.setState))){stripped++;return {}} return tr;
        })]});
        const field=base.field(Language.state), before=syntaxTree(base),history=[], rows=[];
        rows.push(record(before,history)); field.context.work(1e6,doc.length);
        assert.equal(syntaxTree(base),before);assert(syntaxTreeAvailable(base,doc.length));
        assert.equal(ensureSyntaxTree(base,doc.length,0),field.context.tree);rows.push(record(field.context.tree,history));
        const filtered=base.update({effects:Language.setState.of(new(field.constructor)(field.context))});
        assert.equal(stripped,1);assert.equal(filtered.effects.length,0);assert.equal(syntaxTree(filtered.state),field.context.tree);
        const selected=base.update({selection:{anchor:77}}).state;
        assert.equal(syntaxTree(selected),field.context.tree);assert.equal(syntaxTree(base),before);
        const at=doc.indexOf('12,34',8010);const edited=base.update({changes:{from:at,to:at+2,insert:'77'}}).state;
        rows.push(record(syntaxTree(edited),history));
        const pending=EditorState.create({doc,extensions:json()}), old=pending.field(Language.state), ownHistory=[];
        record(syntaxTree(pending),ownHistory);
        let rounds=0;old.context.work(()=>{rounds++;return old.context.parse.parsedPos>=8010;},doc.length);
        const frontier=old.context.parse.parsedPos;assert(frontier>old.context.treeLen);
        const input=pending.update({changes:{from:at,to:at+2,insert:'77'}}).state;assert.equal(input.field(Language.state).context.treeLen,frontier);
        console.log(JSON.stringify({mode:'private',at,coverage:edited.field(Language.state).context.treeLen,rows, frontier, rounds,
            pending:record(syntaxTree(input),ownHistory)}));
    }
    {
        const lines=['head','', '> ```json','> [',...Array(670).fill('>   22,'),'>   ?','> ]','> ```'];
        const doc=lines.join('\n'), strict=jsonLanguage.configure({strict:true});
        const ext=markdown({codeLanguages:()=>strict});
        const state=EditorState.create({doc,extensions:ext}), field=state.field(Language.state), before=syntaxTree(state);
        const fail=fn=>{try{fn();assert.fail('expected syntax error');}catch(e){const m=/^No parse at (\d+)$/.exec(e.message);assert(m);return +m[1];}};
        const idleError=fail(()=>field.context.work(1e6,doc.length));assert.equal(idleError,doc.indexOf('?'));assert.equal(syntaxTree(state),before);
        console.log(JSON.stringify({mode:'strict-mount',coverage:field.context.treeLen,idleError}));
    }
    {
        const work=ParseContext.prototype.work, baseClock=Date.now, doc='[0,'+'1,'.repeat(6000)+'null]', rows=[];
        let times=[],calls=0;const crossing=[];
        ParseContext.prototype.work=function(...args){const previous=Date.now;Date.now=()=>times[Math.min(calls++,times.length-1)];try{return work.apply(this,args)}finally{Date.now=previous}};
        try {
            times=[100,120,121];let state=EditorState.create({doc,extensions:json()});
            const row=()=>({times,calls,coverage:state.field(Language.state).context.treeLen,end:syntaxTree(state).length});
            rows.push(row());calls=0;times=[300,319,320,320,321];state=state.update({changes:{from:0,insert:' '}}).state;rows.push(row());
            for (const clock of [[0,0,20],[0,0,21]]) {
                times=clock;calls=0;state=EditorState.create({doc:'["'+'y'.repeat(3600)+'",null]',extensions:json()});crossing.push(row());
            }
        } finally {ParseContext.prototype.work=work;Date.now=baseClock;}
        assert.deepEqual(rows.map(r=>r.calls),[3,5]);assert.deepEqual(crossing.map(r=>r.coverage),[3000,3603]);console.log(JSON.stringify({mode:'timed',rows,crossing}));
    }
    const doc='[0,'+' '.repeat(80)+'0,{"x":"'+'y'.repeat(1200)+'"},null,0]'+' '.repeat(4700);
    let state=EditorState.create({doc,extensions:json()});
    const field=state.field(Language.state), cx=field.context;
    cx.work(1e6,doc.length);
    state=state.update({effects:Language.setState.of(new (field.constructor)(cx))}).state;
    const work=ParseContext.prototype.work, history=[], rows=[];
    record(syntaxTree(state),history);
    try {
        for(let rounds=85;rounds<=89;rounds++) {
            ParseContext.prototype.work=function(_,target){let n=0;return work.call(this,()=>++n>=rounds,target);};
            const next=state.update({changes:{from:1,to:2,insert:' 1'}}).state;
            rows.push({rounds,coverage:next.field(Language.state).context.treeLen,...record(syntaxTree(next),[...history])});
        }
    } finally {ParseContext.prototype.work=work;}
    assert.deepEqual(rows.map(r=>[r.coverage,r.end]),[[85,86],[86,1294],[1294,1295],[1295,1299],[1299,1300]]);
    console.log(JSON.stringify({mode:'interrupted',rows}));
} finally {rmSync(scratch,{recursive:true,force:true});}
