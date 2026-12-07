// node java_fence_host.mjs <verified archive root>
import assert from 'node:assert/strict';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { pinnedModules } from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const dir = mkdtempSync(join(tmpdir(), 'java-fence-'));
try {
    const { load } = pinnedModules(resolve(process.argv[2]), dir, { offline: true });
    const { javaLanguage } = await load('@codemirror/lang-java');
    const { markdown } = await load('@codemirror/lang-markdown');
    const { EditorState } = await load('@codemirror/state');
    const { Language, ensureSyntaxTree, syntaxTree } = await load('@codemirror/language');
    const { IterMode, NodeProp } = await load('@lezer/common');
    Date.now = () => 0;
    const decl = 'class A<T> { T value; } ';
    const doc =
        'intro\n> ```java\n> ' +
        decl.repeat(80) +
        '\n> class B { /*one\n> two*/ } ' +
        decl.repeat(215) +
        '\n> ```\n';
    const state = EditorState.create({
        doc,
        extensions: markdown({ codeLanguages: () => javaLanguage }),
    });
    function snapshot(s, previous = []) {
        let hash = 2166136261,
            physical = 2166136261,
            segments;
        const objects = [],
            shared = [];
        syntaxTree(s).iterate({
            mode: IterMode.IgnoreMounts,
            enter(n) {
                if (n.name !== 'FencedCode') return;
                const m = n.tree.prop(NodeProp.mounted),
                    origin = n.from + m.overlay[0].from;
                segments = m.overlay.map((r) => [n.from + r.from, n.from + r.to]);
                function visit(o, base, depth) {
                    const old = previous.indexOf(o);
                    if (old !== -1) shared.push([objects.length, old]);
                    objects.push(o);
                    for (const w of [
                        depth,
                        o.children ? o.type.id : -1,
                        base,
                        o.length,
                        ...(o.buffer ?? []),
                    ])
                        physical = Math.imul(physical ^ w, 16777619);
                    o.children?.forEach((child, i) =>
                        visit(child, base + o.positions[i], depth + 1),
                    );
                }
                visit(m.tree, 0, 0);
                let depth = 0;
                m.tree.iterate({
                    enter(n) {
                        for (const v of [
                            depth++,
                            n.type.id,
                            n.from + origin,
                            n.to + origin,
                            +!n.tree,
                        ])
                            hash = Math.imul(hash ^ v, 16777619);
                    },
                    leave() {
                        depth--;
                    },
                });
            },
        });
        assert.ok(segments.length > 1);
        const gap = segments[0][1],
            inside = segments[1][0] + 2;
        const dataAt = (p) => s.languageDataAt('commentTokens', p).map((v) => v.line ?? null);
        return [
            {
                named: hash >>> 0,
                physical: physical >>> 0,
                shared,
                coverage: s.field(Language.state).context.treeLen,
                segments,
                gapData: dataAt(gap + 1),
                bodyData: dataAt(inside),
            },
            objects,
        ];
    }
    const [initial, old] = snapshot(state);
    const edit = state.update({ changes: { from: 0, to: 5, insert: 'heading' } }).state;
    const [prefix, partial] = snapshot(edit, old);
    assert.ok(ensureSyntaxTree(edit, edit.doc.length, Infinity));
    const published = edit.update({}).state;
    const [complete, full] = snapshot(published, partial);
    const stages = [initial, prefix, complete];
    const from = published.doc.toString().indexOf('two');
    const changed = published.update({ changes: { from, to: from + 3, insert: 'four' } }).state;
    const [after] = snapshot(changed, full);
    assert.ok(after.shared.length > 0);
    assert.deepEqual(
        stages.map((s) => s.coverage),
        [3000, 3002, edit.doc.length],
    );
    assert.deepEqual(snapshot(state)[0], initial);
    console.log(
        JSON.stringify({
            lang: 'java',
            host: 'markdown',
            growing: false,
            doc,
            stages,
            from,
            after,
        }),
    );
} finally {
    rmSync(dir, { recursive: true, force: true });
}
