// node java_timed_private.mjs <verified archive root>
import assert from 'node:assert/strict';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { pinnedModules } from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const dir = mkdtempSync(join(tmpdir(), 'java-timed-'));
try {
    const { load } = pinnedModules(resolve(process.argv[2]), dir, { offline: true });
    const pkg = await load('@codemirror/lang-java');
    assert.deepEqual(Object.keys(pkg).sort(), ['java', 'javaLanguage']);
    assert.equal(pkg.java().language, pkg.javaLanguage);
    const { EditorState } = await load('@codemirror/state');
    const { Language, syntaxTree, syntaxTreeAvailable, ensureSyntaxTree } =
        await load('@codemirror/language');
    let now = 0,
        tick = 0;
    Date.now = () => (now += tick);
    const context = (s) => s.field(Language.state).context;
    function sig(tree, to) {
        let hash = 2166136261,
            count = 0;
        tree.iterate({
            enter(n) {
                count++;
                for (const v of [n.type.id, n.from, n.to, +!n.tree])
                    hash = Math.imul(hash ^ v, 16777619);
            },
        });
        return [to, tree.length, count, hash >>> 0];
    }
    const snapshot = (s) => sig(syntaxTree(s), context(s).treeLen);
    for (const top of ['Program', 'ClassContent'])
        for (const ms of [0, 1, 21])
            for (const mode of ['pending', 'staged', 'eof']) {
                const line =
                    top === 'Program'
                        ? 'class A<T> { /*\ud800😀*/ T a; }\n'
                        : 'A<T> f(A<T> n) { /*\ud800😀*/ return n; }\n';
                const doc = line.repeat(280) + 'class Tail {}';
                const parser = pkg.javaLanguage.configure({ top });
                tick = ms;
                const state = EditorState.create({ doc, extensions: parser }),
                    cx = context(state),
                    old = syntaxTree(state);
                const initial = snapshot(state);
                tick = 0;
                const target = mode === 'staged' ? 5411 : doc.length;
                assert.equal(
                    cx.work(
                        (() => {
                            let n = 0;
                            return () => ++n === 70;
                        })(),
                        target,
                    ),
                    false,
                );
                let rounds = 0;
                cx.work(() => {
                    rounds++;
                    return mode === 'pending' && cx.parse.parsedPos >= 4875;
                }, target);
                const ready = syntaxTreeAvailable(state, target) ? sig(cx.tree, cx.treeLen) : null;
                const early = state.update({ selection: { anchor: 2 } }).state;
                const earlySnapshot = snapshot(early);
                tick = ms;
                const edit = doc.indexOf('Tail');
                const changed = state.update({
                    changes: { from: edit, to: edit + 4, insert: 'Z' },
                }).state;
                const selected = state.update({ selection: { anchor: 3 } }).state;
                console.log(
                    JSON.stringify({
                        top,
                        ms,
                        mode,
                        target,
                        rounds,
                        initial,
                        ready,
                        early: earlySnapshot,
                        earlySame: syntaxTree(early) === old,
                        changed: snapshot(changed),
                        selected: snapshot(selected),
                    }),
                );
                assert.equal(syntaxTree(state), old);
            }
    tick = 0;
    for (const top of ['Program', 'ClassContent']) {
        const doc = 'class A {} ' + ' '.repeat(3600) + 'class !';
        const state = EditorState.create({
                doc,
                extensions: pkg.javaLanguage.configure({ top, strict: true }),
            }),
            old = syntaxTree(state);
        function error(f) {
            try {
                f();
                return null;
            } catch (e) {
                const m = /^No parse at (\d+)$/.exec(e.message);
                if (!m) throw e;
                return +m[1];
            }
        }
        const fail = () => ensureSyntaxTree(state, doc.length, Infinity);
        const first = error(fail),
            retry = error(fail),
            repair = error(
                () =>
                    state.update({
                        changes: { from: doc.length - 1, to: doc.length, insert: 'B {}' },
                    }).state,
            );
        console.log(
            JSON.stringify({
                top,
                mode: 'strict',
                first,
                retry,
                repair,
                retained: syntaxTree(state) === old,
            }),
        );
    }
} finally {
    rmSync(dir, { recursive: true, force: true });
}
