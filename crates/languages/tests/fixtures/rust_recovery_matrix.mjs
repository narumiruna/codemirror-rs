// node rust_recovery_matrix.mjs <offline archives> [<Rust source> ...]
import {mkdtempSync, readFileSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const scratch = mkdtempSync(join(tmpdir(), 'cm-rust-matrix-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch, {offline:true});
    const {rustLanguage} = await load('@codemirror/lang-rust');
    const parser = rustLanguage.parser, strict = parser.configure({strict:true});
    const seeds = [
        'struct Row<T> { first: Vec<T>, value: Box<Row<T>> }',
        'fn run<T: Copy>(x: T) -> T { match Some(x) { Some(t) => t, _ => todo!(), } }',
        "impl<'a, T> Read for Source<'a,T> { type Item = &'a T; }",
        'fn f() { let a = r###"\\foo\n\ud800"###; let b = br##"?"##; }',
        'macro_rules! m { ($($a:tt)*) => { n! { $($a)* } }; }',
        '#[cfg(test)] mod tests { use super::{a,b}; #[test] fn test() {} }',
        'pub async fn f() { let x = a::<B<C>>(1..=4).await?; }',
        'fn pat(x: &S) { if let S { a: ref mut y, .. } = x { *y += 1 } }',
        'enum A { /* nest /* * */ x */ X { field: usize }, Y(Bar), }',
        'extern "C" { static mut data: [u8; 3]; }',
        'trait X { type Y: Sized; fn calc(&self) -> impl Iterator<Item=Foo>; }',
        "fn f<T>(x: T) where T: Fn(u32) -> bool { 'out: loop { break 'out; } }",
    ];
    const edits = ['', '=>', '}', ')', '{', '{|', '#"', '/*', '<', '::', "'", '😀', '\udc00', '\n', ';'];
    let seed = 0xd2a3c1f0;
    const pick = n => ((seed=(Math.imul(seed,1664525)+1013904223)>>>0)>>>6)%n;
    function emit(src, id) {
        let error=null;
        try { strict.parse(src); } catch(e) {
            const m=/^No parse at (\d+)$/.exec(e.message); if (!m) throw e; error=+m[1];
        }
        let n=0, named=2166136261, h=named;
        parser.parse(src).iterate({enter(node) {
            for (const x of [node.type.id, node.from, node.to]) {
                named=Math.imul(named^x,16777619); h=Math.imul(h^x,16777619);
            }
            h=Math.imul(h^+!node.tree,16777619); n++;
        }});
        console.log(JSON.stringify([id ?? src.split('').map(c=>c.charCodeAt(0)), error, n, named>>>0, h>>>0]));
    }
    if (process.argv.length>3) {
        for (const path of process.argv.slice(3)) emit(readFileSync(path,'utf8').replaceAll('\r\n','\n'), path);
    } else {
        for(let i=0;i<960;i++){
            let src=seeds[i%seeds.length] + '\n' + seeds[pick(seeds.length)];
            for(let j=0;j<i%5;j++){const a=pick(src.length+1), b=a+pick(5);src=src.slice(0,a)+edits[pick(edits.length)]+src.slice(b);}
            emit(src);
        }
    }
} finally {rmSync(scratch,{recursive:true,force:true});}
