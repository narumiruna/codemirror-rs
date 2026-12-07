// node crates/state/tests/fixtures/number_geometry.mjs target/cm-reference/archives
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'number-geometry-'));
try {
    const name = '@codemirror/state', {load, pins} = pinnedModules(resolve(process.argv[2]), root, {offline:true});
    const {Text, ChangeSet, ChangeDesc, EditorSelection, EditorState, StateField, combineConfig} = await load(name);
    assert.equal(pins.get(name).version, '6.7.6');
    const row = obj => console.log(JSON.stringify(obj));
    const num = n => Object.is(n, -0) ? '-0' : String(n);
    const tryIt = f => { try { return f(); } catch(e) { return e.name; } };
    const line = l => [l.number,num(l.from),num(l.to),JSON.stringify(l.text)];
    function describe(t) {
        const tree = t => [num(t.length), t.lines, t.children?.map(tree) ?? null];
        const lookup = [0,.5,t.length,t.length+.25,NaN].map(p=>[num(p),tryIt(()=>line(t.lineAt(p)))]);
        const byLine = [1,1.25,32.5,t.lines].map(p=>[num(p),tryIt(()=>line(t.line(p)))]);
        return {tree:tree(t), wire:JSON.stringify(t), string:JSON.stringify(t.sliceString(0,undefined,'\ud800|')),lookup,byLine};
    }
    for (const lines of [['a😀b','', 'end\ud800'],Array.from({length:66}, (_,i)=> i%5?'xy':'z')]) {
        const d=Text.of(lines), boundary=d.lines>32?d.line(33).from:3;
        for(const [a,b] of [[.25,.75],[.5,1],[1,1.5],[1.75,3.25],[boundary-.75,boundary-.25],[boundary-.5,d.length-.75],[.75,d.length-.25],[NaN,1]]) {
            const s=d.slice(a,b), ins=Text.of(['!', 'b']);
            row({kind:'text',doc:JSON.stringify(lines),a:num(a),b:num(b),slice:describe(s),
                append:tryIt(()=>describe(s.append(ins))),again:describe(s.slice(.25,1.25)),replace:tryIt(()=>describe(d.replace(a,b,s)))});
        }
    }
    const range=(a,h)=>({anchor:a,head:h});
    for (const [ranges,main] of [[[range(3.5,1.25),range(-1,-1)],0],[[range(.5,.5)],.5],[[range(.25,.25),range(1,1)],1.5],[[range(7,7),range(0,0)],1],[[range(1,1)],1],[[range(0,0)],-1],[[],-1]]) {
        const input=JSON.stringify({doc:'a😀bc',selection:{ranges,main}});
        const describe=s=>({wire:JSON.stringify(s),main:s.main?JSON.stringify(s.main):null});
        row({kind:'selection',input,selection:tryIt(()=>describe(EditorSelection.fromJSON({ranges,main}))),states:[false,true].map(multiple=>tryIt(()=>{
            const s=EditorState.fromJSON(JSON.parse(input), {extensions:EditorState.allowMultipleSelections.of(multiple)});
            const set=ChangeSet.fromJSON([1.5,[1,'XY'],2.5]);
            return [JSON.stringify(s),tryIt(()=>JSON.stringify(s.update({changes:set}).state))];
        }))});
    }
    for (const wire of ['[0.5,-1,2.5,3,0,1,1,-2.5]', '[-2,1,2,-1]', '[1e400,-1]', '[1,"2"]','[1]','[null,-1]']) {
        row({kind:'desc',wire,result:tryIt(()=>{const d=ChangeDesc.fromJSON(JSON.parse(wire));return {wire:JSON.stringify(d),length:num(d.length),newLength:num(d.newLength),inverse:JSON.stringify(d.invertedDesc),gaps:(()=>{let v=[];d.iterGaps((a,b,n)=>v.push([a,b,n].map(num)));return v;})(),touch:[[-1,0],[.5,.75],[1,1],[NaN,2]].map(([a,b])=>d.touchesRange(a,b)),maps:[-1,-0,.25,1,3,4,5,NaN,Infinity].flatMap(p=>[-1,0,1].flatMap(assoc=>[0,1,2,3].map(mode=>[num(p),assoc,mode,tryIt(()=>{const v=d.mapPos(p,assoc,mode);return v===null?null:num(v);})])))};})});
    }
    for(const wire of ['[.5]', '[0.5,[1,"\\ud800",""],[1.25,"b"],2.25]', '[2,[0,""]]','[5]', '[-1,6]', '[1e400]', '[[0,17]]','[["2"]]','{}']) {
        row({kind:'changes',wire,result:tryIt(()=>{const d=ChangeSet.fromJSON(JSON.parse(wire));return {wire:JSON.stringify(d),desc:JSON.stringify(d.desc),inverse:JSON.stringify(d.invert(Text.of(['ab']))),groups:[false,true].map(individual=>{let v=[];d.iterChanges((a,b,c,e,t)=>v.push([[a,b,c,e].map(num),num(t.length),JSON.stringify(t)]),individual);return v;}),apply:tryIt(()=>describe(d.apply(Text.of(['a😀bc']))))};})});
    }
    const d=Text.of(['abc']), ins=d.slice(.5,1), s=EditorState.create({doc:d,selection:EditorSelection.single(1.25)});
    const change=ChangeSet.of({from:1.25,to:2,insert:ins},d.length), end=s.update({changes:change}).state;
    row({kind:'edit',change:JSON.stringify(change),desc:JSON.stringify(change.desc),doc:describe(end.doc),state:JSON.stringify(end)});
    const nan=ChangeSet.of({from:0,to:0,insert:d.slice(NaN)},d.length);
    row({kind:'nanInverse',original:JSON.stringify(nan),inverse:tryIt(()=>JSON.stringify(nan.invert(d)))});
    for(const lines of [['ab','','cd'],Array.from({length:65},(_,i)=>i%3?'xy':'')]) {
        const doc=Text.of(lines), t=doc.slice(.5,doc.length-.75);
        const trace=c=>[0,.5,-.25,2.5,0,1000,-2,0,NaN].map(skip=>{const {value,done,lineBreak}=c.next(skip);return [JSON.stringify(value),done,lineBreak];});
        row({kind:'cursor',doc:JSON.stringify(lines),cursors:[t.iter(),t.iter(-1),t.iterRange(.25,t.length-.5),t.iterRange(t.length-.25,-1),t.iterLines(),t.iterLines(1.25,3.5)].map(trace),equals:[t,t.slice(0),Text.of(t.toJSON()),t.append(Text.of(['!']))].map(v=>t.eq(v))});
    }
    for(const [anchor,head,bidi,assoc] of [[2.5,.25,-1,0],[0,1.5,3.25,1],[2,4,3,0],[-0,0,2,0]]) {
        const r=EditorSelection.range(anchor,head,1.25,bidi,assoc), c=EditorSelection.cursor(1.5,-1,5,.25), change=ChangeDesc.fromJSON([1,-1,4,3]);
        const shape=r=>[num(r.from),num(r.to),num(r.anchor),num(r.head),r.assoc,r.bidiLevel,r.undirectional,r.goalColumn??null];
        const s=EditorSelection.create([r,c],0), mapped=r.map(change);
        row({kind:'range',anchor:num(anchor),head:num(head),bidi,assoc,range:shape(r),mapped:shape(mapped),extend:shape(r.extend(.75,2.25)),eq:[r.eq(mapped),r.eq(EditorSelection.range(anchor,head,1.25)),r.eq(c,true)],selection:JSON.stringify(s),add:JSON.stringify(s.addRange(mapped)),replace:[0,.5,1,3].map(i=>tryIt(()=>JSON.stringify(s.replaceRange(c,i))))});
    }
    for (const n of [7,-0,NaN,Infinity,1e-7,-12345]) {
        const box=()=>combineConfig([{x:n},{x:99}],{}, {x:Object}).x, obj=box();
        const read=(rules,a,b)=>combineConfig([{x:a},{x:b}],{},rules).x;
        row({kind:'box',n:num(n),value:num(obj.valueOf()),wire:JSON.stringify({x:obj}),own:Reflect.ownKeys(obj),
            shared:Object.getPrototypeOf(obj)===Object.getPrototypeOf(box()),fresh:obj!==box(),kept:read({x:Object},obj,99)===obj,
            tag:read(Object.assign(obj,{x:Object.prototype.toString}),1,2),keyName:String(n),key:read({x:Object.prototype.hasOwnProperty,[String(n)]:0},obj,2),
            badReceiver:tryIt(()=>read({x:Number.prototype.valueOf},1,2)),numberProto:Object.getOwnPropertyNames(Number.prototype),constructorKeys:Object.getOwnPropertyNames(Number)});
    }
    const input=JSON.stringify({doc:'A😀|b\ud800',selection:{ranges:[range(2,2),range(4,5)],main:1}});
    const changes=ChangeSet.fromJSON([2,[1,'\ud800'],3]);
    const count=StateField.define({create(){return 0;},update(n,tr){return n + Number(tr.docChanged);}});
    const start=EditorState.fromJSON(JSON.parse(input),{extensions:[count,EditorState.lineSeparator.of('|'),EditorState.allowMultipleSelections.of(true)]});
    const tr=start.update({changes});row({kind:'bridge',input,changes:JSON.stringify(changes),end:JSON.stringify(tr.state),field:tr.state.field(count),remote:num(tr.changes.mapPos(.75))});
    const sets=[[1.25,[2.5,'ab',''],2.25],[[0,'x'],[.5,'Y'],5.5],[6],[[6]],[1,0,[.5],[0,'b'],4.5]];
    const base=Text.of(['abcdef']);
    const describeSet=c=>[JSON.stringify(c),JSON.stringify(c.desc),JSON.stringify(c.apply(base))];
    for (let i=0;i<sets.length;i++) for (const j of [0,1,2]) {
        const a=ChangeSet.fromJSON(sets[i]), b=ChangeSet.fromJSON(sets[j]);
        const follow=ChangeSet.of({from:a.newLength/4,to:a.newLength/2,insert:ins},a.newLength);
        row({kind:'transform',a:JSON.stringify(a),b:JSON.stringify(b),compose:describeSet(a.compose(follow)),
            rebase:[false,true].map(before=>{const mapped=a.map(b,before);return [JSON.stringify(mapped),JSON.stringify(a.mapDesc(b.desc,before)),JSON.stringify(a.desc.mapDesc(b.desc,before)),describeSet(b.compose(mapped))];})});
    }
    // Pin the remaining boundaries separately. A core geometry snapshot is not
    // a registered StateField runtime.
    const caret=StateField.define({create:s=>s.selection.main.head,update:(_,tr)=>tr.newSelection.main.head});
    const fractional=EditorState.create({doc:'abcd',selection:EditorSelection.single(1.5),extensions:caret});
    const editA=ChangeSet.of({from:.5,to:1.5,insert:'a'},4),editB=ChangeSet.of({from:2.5,insert:'x'},4);
    row({kind:'boundaries',field:fractional.update({changes:editB}).state.field(caret),rebase:JSON.stringify(editA.map(editB)),compose:JSON.stringify(editB.compose(editA.map(editB))),
        wrappers:[true,'ab'].map(a=>Object.prototype.toString.call(combineConfig([{x:a},{x:0}],{},{x:Object}).x)),fixed:combineConfig([{x:1},{x:false}],{},Object.assign(Object(3.5),{x:Number.prototype.toFixed})).x});
    const run=(r,a,b)=>combineConfig([{x:a},{x:b}],{},{x:r}).x;
    const convert=value=>JSON.stringify(run(Number,value,123));
    row({kind:'conversion',strings:['0x20000000000001','0x20000000000003','\u00a0-0.25\ufeff','0o17','0b101','0x','-0x1','1_0','Infinity'].map(s=>[s,convert(s)]),
        noArgs:convert({valueOf:Number}),noPrimitive:tryIt(()=>convert(Object.create(null))),
        readonly:tryIt(()=>combineConfig([{['__proto__']:Number},{MAX_VALUE:1}],{},{['__proto__']:(a,b)=>b,MAX_VALUE:(a,b)=>b})),
        radices:[0,2,10,16,36,37].map(r=>[r,tryIt(()=>combineConfig([{x:r},{x:false}],{},Object.assign(Object(-31),{x:Number.prototype.toString})).x)]),
        override:JSON.stringify(Object.assign(Object(7),{valueOf:()=> '0x10'})),toJSON:JSON.stringify({payload:Object.assign(Object(7),{toJSON(k){return k;}})})});
} finally { rmSync(root,{recursive:true,force:true}); }
