// node java_recovery_matrix.mjs <verified archive root>
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { pinnedModules } from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const dir = mkdtempSync(join(tmpdir(), 'java-recovery-'));
try {
    const { load } = pinnedModules(resolve(process.argv[2]), dir, { offline: true });
    const { javaLanguage } = await load('@codemirror/lang-java');
    const seeds = [
        'class C<T> { A<B<C>> v; }',
        'record R(int x, int y) {}',
        'enum Day { A, B; }',
        'interface I { default int n(){ return 0; }}',
        '<T> T m(T t) { return t; }',
        'void f() { var y=(String)s; }',
        'String s="""\nfoo\n""";',
        'A<B<? extends C>> x;',
        'void f(){ try(A x=open()){ x.go(); } catch(Error e){} }',
        'static { arr[i] = f(a -> a+2); }',
    ];
    const ins = [
        '',
        '@',
        '>',
        '/*',
        '"',
        '}',
        ')',
        '(',
        '{',
        '\ud800',
        '😀',
        '::',
        '<-',
        '\n',
        ';',
        'int ',
    ];
    let seed = 0xd4bcf123;
    const pick = (n) => ((seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0) >>> 7) % n;
    for (const top of ['Program', 'ClassContent']) {
        const parser = javaLanguage.parser.configure({ top }),
            strict = parser.configure({ strict: true });
        for (let i = 0; i < 460; i++) {
            let src = seeds[i % seeds.length];
            if (top === 'Program' && i % seeds.length >= 4) src = 'class C { ' + src + ' }';
            for (let j = 0; j < i % 5; j++) {
                const a = pick(src.length + 1);
                src = src.slice(0, a) + ins[pick(ins.length)] + src.slice(a + pick(5));
            }
            let error = null;
            try {
                strict.parse(src);
            } catch (e) {
                const m = /^No parse at (\d+)$/.exec(e.message);
                if (!m) throw e;
                error = +m[1];
            }
            let hash = 2166136261,
                named = 2166136261,
                count = 0;
            parser.parse(src).iterate({
                enter(n) {
                    count++;
                    for (const w of [n.type.id, n.from, n.to]) {
                        hash = Math.imul(hash ^ w, 16777619);
                        named = Math.imul(named ^ w, 16777619);
                    }
                    hash = Math.imul(hash ^ +!n.tree, 16777619);
                },
            });
            console.log(
                JSON.stringify([
                    top,
                    src.split('').map((c) => c.charCodeAt(0)),
                    error,
                    count,
                    named >>> 0,
                    hash >>> 0,
                ]),
            );
        }
    }
} finally {
    rmSync(dir, { recursive: true, force: true });
}
