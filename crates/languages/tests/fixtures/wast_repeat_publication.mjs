// node crates/languages/tests/fixtures/wast_repeat_publication.mjs <offline archives>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const dir = mkdtempSync(join(tmpdir(), 'wast-repeat-'));
const realNow = Date.now;
try {
    const {load,pins} = pinnedModules(resolve(process.argv[2]), dir, {offline:true});
    assert.equal(pins.get('@codemirror/lang-wast').version, '6.0.2');
    assert.equal(pins.get('@lezer/lr').version, '1.4.13');
    assert.equal(pins.get('@lezer/common').version, '1.5.7');
    const pkg = await load('@codemirror/lang-wast');
    assert.deepEqual(Object.keys(pkg).sort(), ['wast','wastLanguage']);
    assert.equal(pkg.wast().language,pkg.wastLanguage);
    const {wastLanguage:{parser}} = pkg;
    const {Tree,TreeFragment} = await load('@lezer/common');
    const form = '(func (result i32) (i32.const 7)) ';
    const text = '(module ' + form.repeat(160) + '(export "tail"))\n' + form.repeat(48);
    const edits = [[text.indexOf('i32.const')+10,1,'19'],[text.lastIndexOf('i32.const')+10+1,1,'3']];
    const hash = rows => rows.reduce((h,r) => r.reduce((h,x)=>Math.imul(h^x,16777619)>>>0,h),2166136261);
    function observe(tree, previous) {
        const named=[];let d=0;
        tree.iterate({enter(n){named.push([d++,n.type.id,n.from,n.to,+!n.tree]);},leave(){d--;}});
        const objects = [], physical = [], shared = [];
        function visit(t,at,depth){
            const kind = t instanceof Tree ? t.type.id : -1;
            const words = kind < 0 ? hash([Array.from(t.buffer)]) : 0;
            physical.push([depth,kind,at,at+t.length,words]);
            if (previous?.has(t)) shared.push([objects.length,previous.get(t)]);
            objects.push(t);
            if(t instanceof Tree)t.children.forEach((c,i)=>visit(c,at+t.positions[i],depth+1));
        }
        visit(tree,0,0);
        return {snapshot:{named:[named.length,hash(named)],physical,shared},index:new Map(objects.map((n,i)=>[n,i]))};
    }
    const {EditorState} = await load('@codemirror/state');
    const {syntaxTree, ensureSyntaxTree, Language} = await load('@codemirror/language');
    Date.now = () => 1; // No wall-clock expiry; compare publications, not host scheduling.
    const stop = (parser, doc, fr, upto) => {const p=parser.startParse(doc,fr);p.stopAt(upto);let tree;while(!(tree=p.advance())){}return tree};
    for(const strict of [false,true]) {
        const p = parser.configure({strict});let doc=text, tree=p.parse(doc), previous = observe(tree);
        console.log(JSON.stringify({strict,step:'seed',...previous.snapshot}));
        for(const [i,[from,len,insert]] of edits.entries()){
            const next = doc.slice(0,from)+insert+doc.slice(from+len);
            const fragments = TreeFragment.applyChanges(TreeFragment.addTree(tree),[{fromA:from,toA:from+len,fromB:from,toB:from+insert.length}]);
            if(i===1){
                const cutoff=3000;
                const stage=observe(stop(p,next,fragments,cutoff),previous.index);
                assert(stage.snapshot.shared.some(([id])=>stage.snapshot.physical[id][1] < 0));
                console.log(JSON.stringify({strict,step:'stage',from,len,insert,cutoff,...stage.snapshot}));
            }
            tree=p.parse(next,fragments); const out=observe(tree,previous.index);
            for(const kind of [-1,p.minRepeatTerm]) assert(out.snapshot.shared.some(([id])=>out.snapshot.physical[id][1]===kind));
            console.log(JSON.stringify({strict,step:'edit',from,len,insert,...out.snapshot}));
            previous=out;doc=next;
        }
        const cold=observe(p.parse(doc),previous.index);
        assert.equal(cold.snapshot.shared.length,0);
        console.log(JSON.stringify({strict,step:'cold',...cold.snapshot}));
        // Delete identical siblings before a retained forest. All surviving
        // buffers must come from their mapped occurrence, not an equal neighbor.
        const remove=2*form.length, left=text.indexOf(form);
        const initial=p.parse(text), original=observe(initial);
        const deletion=TreeFragment.applyChanges(TreeFragment.addTree(initial),[{fromA:left,toA:left+remove,fromB:left,toB:left}]);
        const shrunk=observe(p.parse(text.slice(0,left)+text.slice(left+remove),deletion),original.index);
        assert(shrunk.snapshot.shared.length>0);
        console.log(JSON.stringify({strict,step:'delete',from:left,len:remove,insert:'',...shrunk.snapshot}));
        const {wastLanguage}=pkg;
        let state=EditorState.create({doc:text,extensions:wastLanguage.configure({strict})});
        let prior;
        for(const [step,edit] of [['stock-seed',null],['stock-first',edits[0]],['stock-second',edits[1]],['stock-replace',[0,state.doc.length+1,null]]]) {
            if(edit) {const [from,len,insert]=edit;state=state.update({changes:{from,to:from+len,insert:insert??state.doc}}).state;}
            const current=observe(syntaxTree(state),prior);
            const cutoff=state.field(Language.state).context.treeLen;
            console.log(JSON.stringify({strict,step,cutoff,...current.snapshot}));
            if(step==='stock-replace')assert(!current.snapshot.shared.length);
            prior=current.index;
            if(step==='stock-second'){
                const done=observe(ensureSyntaxTree(state,state.doc.length,Infinity),prior);
                console.log(JSON.stringify({strict,step:'stock-finish',cutoff:state.doc.length,...done.snapshot}));
                prior=done.index;
            }
        }
        // Project ordinary named ranges to the raw editor's UTF-8 bytes,
        // with CRLF represented by one LF in the Lezer input.
        const prefix=';; 🦀\n';
        const bytes=(s,at)=>Buffer.byteLength(s.slice(0,at).replaceAll('\n','\r\n'));
        const logical=(t,s)=>{ const rows=[];let depth=0;t.iterate({enter(n){rows.push([depth++,n.type.id,bytes(s,n.from),bytes(s,n.to)]);},leave(){depth--}});return [rows.length,hash(rows)]; };
        let bdoc=prefix+text, bstate=EditorState.create({doc:bdoc,extensions:wastLanguage.configure({strict})});
        let full=p.parse(bdoc);
        for(const [step,edit] of [['bytes-seed',null],['bytes-first',edits[0]],['bytes-second',edits[1]]]) {
            let change;
            if(edit){const [at,len,insert]=edit, from=prefix.length+at;
                change={from:bytes(bdoc,from),len,insert};
                bstate=bstate.update({changes:{from,to:from+len,insert}}).state;
                const fs=TreeFragment.applyChanges(TreeFragment.addTree(full),[{fromA:from,toA:from+len,fromB:from,toB:from+insert.length}]);
                bdoc=bstate.doc.toString();full=p.parse(bdoc,fs);
            }
            const cutoff=bstate.field(Language.state).context.treeLen;
            console.log(JSON.stringify({step,strict,...change,eof:logical(full,bdoc),stock:logical(syntaxTree(bstate),bdoc),through:bytes(bdoc,cutoff)}));
        }
        // addTree keeps an overlapping fragment if it extends beyond the
        // partial stage. The stage owns the head; the old edition owns the tail.
        const large=text+form.repeat(352);
        const initialState=EditorState.create({doc:large,extensions:wastLanguage.configure({strict})});
        const baseline=ensureSyntaxTree(initialState,large.length,Infinity), bi=observe(baseline);
        const at=38, next=large.slice(0,at)+'19'+large.slice(at+1);
        const mapped=TreeFragment.applyChanges(TreeFragment.addTree(baseline),[{fromA:at,toA:at+1,fromB:at,toB:at+2}]);
        const partial=stop(p,next,mapped,3000),pi=observe(partial,bi.index);
        const result=p.parse(next,TreeFragment.addTree(partial,mapped,true));
        const final=observe(result,pi.index).snapshot;
        const previousObjects=observe(result,bi.index).snapshot.shared;
        const tail=previousObjects.filter(([id])=>final.physical[id][2]>=partial.length);
        assert(tail.length && final.shared.length);
        const single=observe(p.parse(next,TreeFragment.addTree(partial,[],true)),bi.index).snapshot;
        assert(!single.shared.some(([id])=>single.physical[id][2]>=partial.length));
        console.log(JSON.stringify({strict,step:'mixed-seed',...bi.snapshot}));
        console.log(JSON.stringify({strict,step:'mixed-stage',from:at,len:1,insert:'19',...pi.snapshot}));
        console.log(JSON.stringify({strict,step:'mixed-finish',prior:previousObjects,...final}));
    }
} finally {Date.now = realNow; rmSync(dir,{recursive:true,force:true});}
