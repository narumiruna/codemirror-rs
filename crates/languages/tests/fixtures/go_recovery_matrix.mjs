// node go_recovery_matrix.mjs <offline archive directory>
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const scratch=mkdtempSync(join(tmpdir(),'go-recovery-'));
try {
    const {load}=pinnedModules(resolve(process.argv[2]),scratch,{offline:true});
    const {goLanguage}=await load('@codemirror/lang-go');
    const strict=goLanguage.parser.configure({strict:true});
    let seed=121;
    const rand=n=>(seed=(Math.imul(1664525,seed)+1013904223)>>>0)%n;
    const bodies=[
        'func (s *S[T]) F(x T) ([]T,error) { a := []T{x}; return a,nil }',
        'type S[T comparable] struct { x T; U []struct{v T} }',
        'func F[T interface{~int|~string}](x T) T { switch y := any(x).(type) {case int: go f(y); default: defer f(x)}; return x }',
        'func main(){for i := range N { select { case c <- x: continue; case v := <-r: print(v); default: break } }}',
        'type IF interface{M([]int) map[bool][2]S}; var _ IF = (*S)(nil)',
        'var f = func(x ...int) []int { return append([]int(nil), x[1:len(x):cap(x)]...) }'
    ];
    const insertions=['','[T](','\ncase:','/*','struct','}', '.(', 'chan<-', 'f', ')('];
    function damage() {
        let source='package p\n'+bodies[rand(bodies.length)]+'\n'+bodies[rand(bodies.length)]+'\n';
        for(let j=1+rand(5);j--;){
            const at=rand(source.length), cut=rand(6);
            source=source.slice(0,at)+insertions[rand(insertions.length)]+source.slice(at+cut);
        }
        return source;
    }
    function* markerInputs() {
        for (const pad of [0, 24, 25, 26, 50, 1024]) {
            const comment = '//' + 'x'.repeat(pad) + '\n';
            yield 'case a.b:\n' + comment;
            yield 'switch t.(type) {\ncase *a.B, *a.C:\n' + comment + 'default:\n';
            yield 'package p\nfunc f(t any){ switch t.(type) { case int:\n' + comment + 'default: return } }\n';
        }
    }
    const inputs = process.argv.includes('--skipped-markers') ? markerInputs() : Array.from({length:1500}, damage);
    for (const source of inputs) {
        let error=null;
        try {strict.parse(source);} catch (e) {
            const offset=/^No parse at (\d+)$/.exec(e.message);
            if(!offset) throw e;
            error=Number(offset[1]);
        }
        let count=0, hash=2166136261, depth=0, packed=2166136261;
        goLanguage.parser.parse(source).iterate({enter(n){
            count++;
            for(const v of [depth++,n.type.id,n.from,n.to]) hash=Math.imul(hash^v,16777619);
            packed=Math.imul(packed^(n.tree===null?1:0),16777619);
        },leave(){depth--;}});
        console.log(JSON.stringify([source,error,count,hash>>>0,packed>>>0]));
    }
} finally {rmSync(scratch,{recursive:true,force:true});}
