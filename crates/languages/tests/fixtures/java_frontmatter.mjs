// node java_frontmatter.mjs <offline archive root>
import assert from 'node:assert/strict';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { resolve, join } from 'node:path';
import { pinnedModules } from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const dir = mkdtempSync(join(tmpdir(), 'java-body-'));
try {
    const { load } = pinnedModules(resolve(process.argv[2]), dir, { offline: true });
    const { javaLanguage } = await load('@codemirror/lang-java');
    const { yamlFrontmatter } = await load('@codemirror/lang-yaml');
    const { NodeProp, IterMode, TreeFragment } = await load('@lezer/common');
    Date.now = () => 0;
    for (const top of ['Program', 'ClassContent']) {
        const doc =
            '---\nk: 123\n---\n' +
            (top === 'Program' ? 'class A { T<U> f; }\n' : 'T<U> method() { return x; }\n').repeat(
                255,
            );
        const strict = javaLanguage.configure({ top, strict: true });
        const ext = yamlFrontmatter({ content: strict });
        function sample(tree, previous) {
            let start, end, m;
            tree.iterate({
                mode: IterMode.IgnoreMounts,
                enter(n) {
                    if (n.name === 'Body') {
                        start = n.from;
                        end = n.to;
                        m = n.tree.prop(NodeProp.mounted).tree;
                    }
                },
            });
            const objects = [],
                shared = [];
            let hash = 2166136261;
            function visit(o, at) {
                const j = previous.indexOf(o);
                if (j >= 0) shared.push([objects.length, j]);
                objects.push(o);
                for (const w of [o.children ? o.type.id : -1, at, o.length, ...(o.buffer ?? [])])
                    hash = Math.imul(hash ^ w, 16777619);
                o.children?.forEach((ch, i) => visit(ch, at + o.positions[i]));
            }
            visit(m, 0);
            return [{ start, end, hash: hash >>> 0, shared }, objects];
        }
        // Drive complete parseMixed for each edit; the YAML wrapper in Rust is synchronous.
        const parser = ext.language.parser;
        let text = doc,
            tree = parser.parse(text),
            prior = [];
        const stages = [];
        for (const delta of [null, [7, 10, '"😀"'], [top === 'Program' ? 1555 : 1627, 0, ' ']]) {
            let edit = delta;
            if (edit && !edit[1]) {
                const at = text.indexOf('T<U>', edit[0]);
                edit = [at, at, ' '];
            }
            if (edit) {
                const [a, b, ins] = edit;
                text = text.slice(0, a) + ins + text.slice(b);
                tree = parser.parse(
                    text,
                    TreeFragment.applyChanges(TreeFragment.addTree(tree), [
                        { fromA: a, toA: b, fromB: a, toB: a + ins.length },
                    ]),
                );
            }
            const [obs, objects] = sample(tree, prior);
            stages.push({ edit, ...obs });
            prior = objects;
        }
        const pos = text.indexOf('T<U>') + 2,
            broken = text.slice(0, pos) + '!' + text.slice(pos);
        let error;
        try {
            parser.parse(broken);
        } catch (e) {
            error = +/^No parse at (\d+)$/.exec(e.message)[1];
        }
        assert.equal(typeof error, 'number');
        console.log(JSON.stringify({ top, stages, pos, error }));
    }
} finally {
    rmSync(dir, { recursive: true, force: true });
}
