// node cpp_fork_stages.mjs <offline archives>
import {mkdtempSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join,resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const dir=mkdtempSync(join(tmpdir(),'cpp-forks-'));
try {
    const {load}=pinnedModules(resolve(process.argv[2]),dir,{offline:true});
    const p=(await load('@codemirror/lang-cpp')).cppLanguage.parser;
    const strict=p.configure({strict:true});
    const templates=['template<class T> auto f(T x) -> decltype(x.g()) { return x.template g<X<Y<int>>>(x); }',
        'auto f(){ return []<typename T>(T &&x) requires C<T> { return (T)x + T(x); }; }',
        'template<class T> struct A { A<T> *f(T (*g)(int)) { T(a)(b); return g(a<b>(c)); } };',
        '#define VAL(A) (A)\nstruct X { int (Y::*p)(int); decltype(foo<foo<int>>(0)) x; };',
        'namespace A { template<class T> concept C = requires(T v) { {v << 2} -> D<T>; }; }'];
    const tokens=['>', 'template', '::', '){', '', 'typename', 'R"foo(', '/*', '>>', '&&'];
    let seed=793;
    const next=n=>(seed=(Math.imul(seed,1664525)+1013904223)>>>0)%n;
    function hash(tree){let h=2166136261,d=0,count=0;tree.iterate({enter(n){count++;for(const w of [d++,n.type.id,n.from,n.to,+!n.tree])h=Math.imul(h^w,16777619);},leave(){d--;}});return [count,h>>>0];}
    for(let i=0;i<240;i++){
        let doc=templates[i%templates.length]+'\n'+templates[next(templates.length)];
        for(let j=0;j<i%4;j++){const at=next(doc.length);doc=doc.slice(0,at)+tokens[next(tokens.length)]+doc.slice(at+next(5));}
        let err=null;try{strict.parse(doc);}catch(e){if(!/^No parse at \d+$/.test(e.message))throw e;err=+e.message.slice(12);}
        const cutoff=next(doc.length),job=p.startParse(doc);job.stopAt(cutoff);let tree;while(!(tree=job.advance())){}
        console.log(JSON.stringify([doc,err,cutoff,hash(tree),hash(p.parse(doc))]));
    }
}finally{rmSync(dir,{recursive:true,force:true});}
