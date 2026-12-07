// Capture with: node config_realm.mjs ARCHIVES. With --host, execute only
// individual property operations. The Rust caller controls the merge.
import {mkdtempSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join,resolve} from 'node:path';
import {createInterface} from 'node:readline';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const names=['intl','replace','receiver','delete default','throw','bigint','brand','iterator close','iterator throws'];
function scenario(name) {
    const events=[], next=(a,b)=>b;
    let inputs,defaults={},rules={},saved,report=r=>r.x;
    switch(name) {
    case 'intl': inputs=[{x:'de-DE'},{x:{minimumFractionDigits:2}}];rules=Object.assign(Object(1234.5),{x:Number.prototype.toLocaleString});break;
    case 'replace': inputs=[{x:/[ab]/g},{x:(s,p)=>{events.push([s,p]);return String(p)}}];rules=Object.assign(Object('baa'),{x:String.prototype.replaceAll});break;
    case 'receiver': {
        const proto={get probe(){saved=this;events.push('probe');return 1}};
        inputs=[{['__proto__']:proto},{probe:1,later:7,get final(){events.push(saved.later);return saved}}];rules={['__proto__']:next};report=r=>[saved===r,r.final===r,r.later];break;
    }
    case 'delete default': inputs=[]; defaults=Object.assign(Object.create({parent:4}),{getPlaceholder:0,obsolete:7});Object.defineProperty(defaults,'getPlaceholder',{enumerable:true,get(){delete this.obsolete;events.push('delete');return 1}});report=r=>Object.entries(r);break;
    case 'throw': inputs=[{x:1},{x:2,get never(){throw new Error('after conflict')}}];rules=new Proxy({x:next},{get(t,k){events.push(k);throw new RangeError('rule getter')}});break;
    case 'bigint': inputs=[{x:4n},{x:Symbol.for('tag')}];rules={x(a,b){events.push(this===rules);return a+BigInt(b.description.length)}};report=r=>String(r.x);break;
    case 'iterator close': case 'iterator throws':
        inputs=(function*(){try{events.push('next');yield {get x(){events.push('get');return 1}};events.push('next');if(name==='iterator throws')throw new SyntaxError('next');yield {x:2};events.push('unexpected')}finally{events.push('finally')}})();rules={x(){events.push('rule');throw new RangeError('stop')}};break;
    case 'brand': inputs=[{x:1},{x:2}];rules=new Proxy(Object.assign(Object(.25),{x:Number.prototype.toFixed}),{});break;
    }
    return {inputs,defaults,rules,report,events};
}
if(process.argv[2]!=='--host') {
    const dir=mkdtempSync(join(tmpdir(),'state-realm-'));
    try {const {load}=pinnedModules(resolve(process.argv[2]),dir,{offline:true});const {combineConfig}=await load('@codemirror/state');for(const name of names){const s=scenario(name);let result;try{result=s.report(combineConfig(s.inputs,s.defaults,s.rules))}catch(e){result={error:e.name}}console.log(JSON.stringify({name,result,events:s.events}))}}finally{rmSync(dir,{recursive:true,force:true})}
} else {
    let values=[],s;
    const id=v=>{const n=values.findIndex(x=>Object.is(x,v));if(n>=0)return n;values.push(v);return values.length-1};
    const value=v=>v===undefined?null:{id:id(v),eq:Number.isNaN(v)?null:id(v===0?0:v)};
    const units=s=>Array.from({length:s.length},(_,i)=>s.charCodeAt(i));
    const ops={
        begin(name){values=[];s=scenario(name);return [id(s.inputs),id(s.defaults),id(s.rules)]},new(){return id({})},
        keys(o){return Reflect.ownKeys(values[o]).filter(k=>typeof k==='string').map(units)},
        own(o,k){return Object.getOwnPropertyDescriptor(values[o],String.fromCharCode(...k))?.enumerable??null},
        get(o,k){return value(values[o][String.fromCharCode(...k)])},set(o,k,v){values[o][String.fromCharCode(...k)]=values[v];return null},
        call(f,o,a,b){return value(Reflect.apply(values[f],values[o],[values[a],values[b]]))},
        of(o){return id(values[o][Symbol.iterator]())},item(i){const {done,value}=values[i].next();return done?null:id(value)},close(i){values[i].return?.();return null},
        iter(o){return id((function*(){for(const k in values[o])yield k})())},next(i){const {done,value}=values[i].next();return done?null:units(value)},
        finish(o){return [s.report(values[o]),s.events]},events(){return s.events},
    };
    for await (const line of createInterface({input:process.stdin})) {const [method,...args]=JSON.parse(line);try{console.log(JSON.stringify({ok:ops[method](...args)}))}catch(e){console.log(JSON.stringify({error:e.name}))}}
}
