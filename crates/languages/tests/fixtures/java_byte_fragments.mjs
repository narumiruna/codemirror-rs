// node java_byte_fragments.mjs <verified archive root>
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { pinnedModules } from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const dir = mkdtempSync(join(tmpdir(), 'java-byte-'));
try {
    const { load } = pinnedModules(resolve(process.argv[2]), dir, { offline: true });
    const { javaLanguage } = await load('@codemirror/lang-java');
    const { TreeFragment } = await load('@lezer/common');
    const line = 'class A { /*😀*/ int n; }\n';
    const text = line.repeat(300);
    const parser = javaLanguage.parser;
    const partial = parser.startParse(text);
    partial.stopAt(3000);
    let prefix;
    while (!(prefix = partial.advance())) {}
    const initial = TreeFragment.addTree(prefix, [], true);
    const old = parser.parse(text, initial);
    const at = text.indexOf('n;', 3634);
    const edits = [{ fromA: at, toA: at + 1, fromB: at, toB: at + 6 }];
    const next = parser.parse(
        text.slice(0, at) + 'longer' + text.slice(at + 1),
        TreeFragment.applyChanges(TreeFragment.addTree(old), edits),
    );
    function sample(t, prev) {
        const objects = [],
            shared = [];
        let hash = 2166136261;
        function visit(o, base) {
            let j = prev.indexOf(o);
            if (j >= 0) shared.push([objects.length, j]);
            objects.push(o);
            for (const w of [o.children ? o.type.id : -1, base, o.length, ...(o.buffer ?? [])])
                hash = Math.imul(hash ^ w, 16777619);
            o.children?.forEach((c, i) => visit(c, base + o.positions[i]));
        }
        visit(t, 0);
        return [objects, { hash: hash >>> 0, shared }];
    }
    const [objects, before] = sample(old, []);
    const [, after] = sample(next, objects);
    console.log(JSON.stringify({ line, at, before, after }));
} finally {
    rmSync(dir, { recursive: true, force: true });
}
