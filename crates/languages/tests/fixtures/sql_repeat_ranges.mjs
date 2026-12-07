// node sql_repeat_ranges.mjs target/cm-reference/archives > sql_repeat_ranges.json
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const scratch = mkdtempSync(join(tmpdir(),'sql-repeat-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]),scratch,{offline:true});
    const sql = await load('@codemirror/lang-sql');
    const {TreeFragment,NodeProp} = await load('@lezer/common');
    assert.deepEqual(Object.keys(sql).sort(), ['Cassandra','MSSQL','MariaSQL','MySQL','PLSQL','PostgreSQL','SQLDialect','SQLite','StandardSQL','keywordCompletionSource','schemaCompletionSource','sql'].sort());
    const {Compartment,EditorState} = await load('@codemirror/state');
    const {ensureSyntaxTree} = await load('@codemirror/language');
    // configureLanguage forwards LR options. SQL has no LR dialect flags or
    // specializers, but even a transparent wrapper observes each new parse.
    let wrapped=0;
    const s=sql.StandardSQL, observed=s.configureLanguage({wrap(inner){wrapped++;return inner;},dialect:'unknown',specializers:[]});
    assert.equal(observed.language.parser.parse('select x;').toString(),s.language.parser.parse('select x;').toString());
    assert.equal(wrapped,1);
    const cases = [];
    for (const [shape, dialect] of [['items','StandardSQL'],['statements','MariaSQL'],['path','PostgreSQL'],['repair','SQLite'],['ranges','Cassandra'],['mask','MSSQL'],['lookahead','PLSQL'],['threshold','MySQL'],['ahead','PostgreSQL'],['range-edit','Cassandra'],['range-error','SQLite'],['origin','MySQL'],['balanced','StandardSQL'],['flatten','StandardSQL'],['unicode','PostgreSQL'],['cfg128','MySQL'],['cfg2048','StandardSQL'],['cfg0','SQLite'],['prefix','PostgreSQL']]) {
        const buffer=shape.startsWith('cfg')?Number(shape.slice(3)):null;
        const configured=buffer==null ? sql[dialect]:sql[dialect].configureLanguage({bufferLength:buffer,top:'Script'},'reports').configureLanguage({});
        const parser = configured.language.parser;
        if (buffer!=null) {
            assert.equal(parser.bufferLength,buffer);
            assert.equal(configured.language.data,sql[dialect].language.data);
            assert.throws(()=>configured.configureLanguage({top:'Other'}),/Invalid top rule name Other/);
            const strict=configured.configureLanguage({strict:true}).configureLanguage({});
            assert.throws(()=>strict.language.parser.parse('select ('),/No parse at 8/);
            assert.doesNotThrow(()=>strict.configureLanguage({strict:false}).language.parser.parse('select ('));
        }
        const body = shape === 'unicode' ? "select ("+"'🦀' x ".repeat(1500)+');' : shape === 'ahead' ? 'select x; '.repeat(300)+'select '+'x '.repeat(540)+'a'+' '.repeat(700)+';'+'select x; '.repeat(200) : shape === 'statements' ? 'select x; '.repeat(750) : shape === 'path' ? 'select '+ 't.'.repeat(3580)+'id;' : shape === 'repair' ? 'select (a);'+' '.repeat(180)+'select ('+'x '.repeat(3600)+');' : 'select ('+'x '.repeat(shape === 'cfg0'?250:shape === 'cfg128'?850:shape === 'threshold' ? 1900 : ['balanced','flatten'].includes(shape) ? 6500 : 3600)+');';
        const ranged = ['ranges','mask','origin','range-edit','range-error'].includes(shape), gap = '[ignored]';
        const prefix = ranged ? '#head#' : '';
        const seam = 901;
        const before = prefix+(ranged ? body.slice(0,seam)+gap+body.slice(seam) : body);
        const mount = ranged ? [[prefix.length,prefix.length+seam],[prefix.length+seam+gap.length,before.length]] : [[0,before.length]];
        const pos = shape === 'prefix'?before.length-4:shape === 'unicode' ? before.indexOf('x',Math.floor(before.length*.4)) : shape === 'flatten' ? 2900 : shape === 'repair' ? 9 : shape === 'origin' ? 1 : shape === 'ahead' ? 4400 : ['range-edit','range-error'].includes(shape) ? 3500 : ranged ? prefix.length+seam+1 : Math.floor(before.length*.4);
        const del = shape === 'flatten' ? 7610 : shape === 'repair' ? 1 : 0;
        const add = shape === 'range-edit' ? 'new_col' : shape === 'range-error' ? ']' : shape === 'repair' ? ']'  : ['mask','flatten'].includes(shape) ? '' : shape === 'lookahead' ? '/*' : ' ';
        const after = before.slice(0,pos)+add+before.slice(pos+del);
        const diff = add.length - del;
        const next = mount.map(([a,b])=>[a+(a>pos ? diff : 0), b+(b>pos ? diff : 0)]);
        if (shape === 'mask') next[0][1]-=160;
        const ranges = rs=>rs.map(([from,to])=>({from,to}));
        const old = parser.parse(before,[],ranges(mount));
        if (shape === 'ahead') {
            const seen=[];
            function walk(t,pos){if (!t.children) return; const a=t.prop(NodeProp.lookAhead); if(a)seen.push([t.type.id,pos,t.length,a]); t.children.forEach((child,i)=>walk(child,pos+t.positions[i]));}
            walk(old,0);
            assert.deepEqual(seen,[[33,3000,1088,700],[33,3064,1024,700]]);
        }
        const changes = shape === 'mask' ? [{fromA:next[0][1], toA:mount[0][1], fromB:next[0][1],toB:mount[0][1]}] : [{fromA:pos,toA:pos+del,fromB:pos,toB:pos+add.length}];
        const fr = TreeFragment.applyChanges([new TreeFragment(prefix.length,before.length,old,-prefix.length,false,false)],changes);
        const live = parser.startParse(after,fr,ranges(next)), active = [];
        const tryReuse = live.tryReuse;
        live.tryReuse = function(...args) {
            const tree = tryReuse.apply(this,args);
            if (tree && this.recovering) active.push([this.recovering,args[1],tree.type.id,tree.length]);
            return tree;
        };
        let edited; while (!(edited=live.advance())) {}
        const cold = parser.parse(after,[],ranges(next));
        if (shape === 'repair') assert.deepEqual(active, [[2,198,28,7202],[2,198,28,7202]]);
        function rows(tree) {
            const rows=[]; let hash=2166136261, packed=2166136261, depth=0;
            tree.iterate({enter(n){for(const v of [depth++,n.type.id,n.from,n.to]) hash=Math.imul(hash^v,16777619)>>>0;
                const node=n.node; packed=Math.imul(packed ^ Number(!node.tree),16777619)>>>0; rows.push([node.tree || node.context.buffer,node.tree ? -1 : node.index]);
            },leave(){depth--}}); return {rows,hash,packed};
        }
        function compare(original, updated) {
        const oldIds = new Map();
        original.rows.forEach(([obj,off],i)=>{if(!oldIds.has(obj))oldIds.set(obj,new Map());oldIds.get(obj).set(off,i)});
        const shared=[];
        updated.rows.forEach(([obj,off],i)=>{const j=oldIds.get(obj)?.get(off); if(j===undefined)return;
            const last=shared.at(-1); if(last && last[0]+last[2]===j && last[1]+last[2]===i)last[2]++; else shared.push([j,i,1]);});
        return shared;
        }
        const original=rows(old), updated=rows(edited), fresh=rows(cold);
        function byteHash(tree,doc) {
            const ends=[0], enc=new TextEncoder(); let bytes=0, depth=0, hash=2166136261;
            for(const ch of doc) { bytes+=enc.encode(ch).length; for(let i=0;i<ch.length;i++)ends.push(bytes); }
            tree.iterate({enter(n){for(const v of [depth++,n.type.id,ends[n.from],ends[n.to]])hash=Math.imul(hash^v,16777619)>>>0;},leave(){depth--}});
            return hash;
        }
        const byte=!ranged ? {old:byteHash(old,before),warm:byteHash(edited,after),cold:byteHash(cold,after)} : null;
        let second=null;
        if (['items','path','statements','ranges','range-edit','origin','balanced','repair','range-error','lookahead','flatten','unicode','prefix'].includes(shape)) {
            const at=shape==='balanced'?10010:shape==='unicode'?after.indexOf('x',5100):5100, doc=after.slice(0,at)+' '+after.slice(at);
            const mount=next.map(([lo,hi])=>[lo+(lo>at?1:0),hi+(hi>at?1:0)]);
            const fr=TreeFragment.applyChanges([new TreeFragment(next[0][0],after.length,edited,-next[0][0],false,false)], [{fromA:at,toA:at,fromB:at,toB:at+1}]);
            const w=parser.parse(doc,fr,ranges(mount)), f=parser.parse(doc,[],ranges(mount));
            const nextWarm=rows(w), nextCold=rows(f);
            if(byte)byte.second=byteHash(w,doc);
            second={at,mount,hash:nextWarm.hash,cold:nextCold.hash,packed:nextWarm.packed,coldPacked:nextCold.packed,shared:compare(updated,nextWarm)};
        }
        let switches=null;
        if (shape === 'items') {
            const stock=sql.StandardSQL, prop=new NodeProp(), slot=new Compartment();
            const state=EditorState.create({doc:before,extensions:slot.of(stock.extension)});
            const node=t=>t.resolveInner(22,1);
            const first=node(ensureSyntaxTree(state,before.length,Infinity));
            switches=[];
            for (const [key,d] of [['stock',stock],['rename',stock.configureLanguage({},'reports')],['property',stock.configureLanguage({props:[prop.add({Identifier:42})]})],['dialect',sql.MySQL]]) {
                const next=state.update({changes:{from:pos,to:pos+del,insert:add},effects:slot.reconfigure(d.extension)}).state;
                const n=node(ensureSyntaxTree(next,after.length,Infinity));
                const raw=node(d.language.parser.parse(after,fr));
                // Explicit foreign fragments on a raw parser are not an editor reconfiguration.
                switches.push([key,n.context.buffer===first.context.buffer,n.type.prop(prop)??null,raw.context.buffer===node(old).context.buffer]);
            }
            assert.deepEqual(switches,[['stock',true,null,true],['rename',false,null,true],['property',false,42,true],['dialect',false,null,true]]);
        }
        // Observe actual selected Trees, physical row identity and node types.
        // A packed child's type belongs to its TreeBuffer's set, not to the
        // parser that built its new parent.
        const raw=[];
        function rawCase(key, d, prop, src=before, at=pos, insert=add, side='both') {
            const target=d.language.parser, initial=parser.parse(src,[],ranges(mount));
            const doc=src.slice(0,at)+insert+src.slice(at+del);
            const selected=next.map(([a,b],i)=>[a,b+(i===next.length-1?doc.length-after.length:0)]);
            let fragments=TreeFragment.applyChanges(
                [new TreeFragment(prefix.length,src.length,initial,-prefix.length,false,false)],
                key==='mask' ? changes : [{fromA:at,toA:at+del,fromB:at,toB:at+insert.length}]);
            if(side==='left') fragments=fragments.slice(0,1);
            if(side==='right') fragments=fragments.slice(1);
            const parse=target.startParse(doc,fragments,ranges(selected)), take=parse.tryReuse, chosen=[];
            parse.tryReuse=function(...args) {
                const t=take.apply(this,args);
                if(t) chosen.push([args[1],t.type.id,t.length]);
                return t;
            };
            let tree; while(!(tree=parse.advance())) {}
            let types=2166136261;
            tree.iterate({enter(n) {
                for(const word of [n.type===parser.nodeSet.types[n.type.id],
                    n.type===target.nodeSet.types[n.type.id],n.type.prop(prop)??0])
                    types=Math.imul(types^Number(word),16777619)>>>0;
            }});
            const shared=compare(rows(initial),rows(tree));
            const fresh=rows(target.parse(doc,[],ranges(selected))).hash;
            raw.push({key,at,insert,side,selected,chosen,shared,types,
                hash:rows(tree).hash,packed:rows(tree).packed,fresh,
                changed:target.nodeSet.types.flatMap((t,i)=>t!==parser.nodeSet.types[i]?[i]:[])});
            return tree;
        }
        const prop=new NodeProp(), marked=configured.configureLanguage({props:[prop.add({Identifier:42})]});
        if(shape==='items') {
            for(const [key,d] of [['stock',configured],['rename',configured.configureLanguage({},'reports')],
                ['property',marked],['mysql',sql.MySQL],
                ['repeat',configured.configureLanguage({props:[prop.add(t=>t.isAnonymous?42:undefined)]})]]) {
                const t=rawCase(key,d,prop);
                if(key==='property') {
                    assert.equal(t.resolveInner(22,1).type,parser.nodeSet.types[18]);
                    assert.equal(t.resolveInner(pos+1,1).type,d.language.parser.nodeSet.types[18]);
                    assert.equal(t.resolveInner(pos+1,1).type.prop(prop),42);
                }
            }
            rawCase('new-token',sql.MySQL,prop,before,pos,'div ');
            rawCase('left',marked,prop,before,pos,add,'left');
            rawCase('right',marked,prop,before,pos,add,'right');
            const capped=configured.configureLanguage({bufferLength:1803});
            rawCase('cutoff',capped,prop,before,pos,'  ');
            rawCase('above',capped,prop,before,pos,'   ');
            assert.equal(raw.at(-2).chosen.length,0);
            assert(raw.at(-1).chosen.length>0);
            // The retained repeat keeps its StandardSQL lexical decisions.
            rawCase('lexical',sql.MySQL,prop,before.replace('x x','div'),pos,add);
            assert.notEqual(raw.at(-1).hash,raw.at(-1).fresh);
        } else if(shape==='ahead') {
            for(const at of [4400,4788,4789,4900]) rawCase('ahead',marked,prop,before,at);
        } else if(shape==='mask') {
            rawCase('mask',marked,prop);
        } else if(shape==='ranges' || shape==='range-edit') {
            rawCase('ranged',marked,prop);
        }
        let error=null;
        try {parser.configure({strict:true}).parse(after,[],ranges(next))} catch(e){error=Number(/No parse at (\d+)/.exec(String(e))[1])}
        cases.push({shape,dialect,buffer,mount,next,pos,del,add,old:original.hash,warm:updated.hash,cold:fresh.hash,error,active,switches,raw,byte,shared:compare(original,updated),packed:updated.packed,coldPacked:fresh.packed,second});
    }
    console.log(JSON.stringify(cases));
} finally {rmSync(scratch,{recursive:true,force:true})}
