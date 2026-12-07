// node java_generic_cutoffs.mjs <verified archive root>
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { pinnedModules } from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
const dir = mkdtempSync(join(tmpdir(), 'java-generics-'));
try {
    const { load } = pinnedModules(resolve(process.argv[2]), dir, { offline: true });
    const { javaLanguage } = await load('@codemirror/lang-java');
    for (const top of ['Program', 'ClassContent'])
        for (const depth of [8, 24, 80, 200, 512])
            for (const spaced of [true, false]) {
                const field =
                    'A<'.repeat(depth) + 'X' + (spaced ? ' >' : '>').repeat(depth) + ' field;';
                const doc = top === 'Program' ? 'class C { ' + field + ' }' : field;
                for (const stop of [
                    Math.trunc(doc.length * 0.34),
                    Math.trunc(doc.length * 0.81),
                    doc.length,
                ])
                    for (const strict of [false, true]) {
                        const parse = javaLanguage.parser
                            .configure({ top, strict })
                            .startParse(doc);
                        if (stop < doc.length) parse.stopAt(stop);
                        let hash = 2166136261,
                            count = 0,
                            error = null;
                        try {
                            let t;
                            while (!(t = parse.advance())) {}
                            t.iterate({
                                enter(n) {
                                    count++;
                                    for (const w of [n.type.id, n.from, n.to, +!n.tree])
                                        hash = Math.imul(hash ^ w, 16777619);
                                },
                            });
                        } catch (e) {
                            const m = /^No parse at (\d+)$/.exec(e.message);
                            if (!m) throw e;
                            error = +m[1];
                        }
                        console.log(
                            JSON.stringify([
                                top,
                                depth,
                                spaced,
                                stop,
                                strict,
                                error,
                                count,
                                hash >>> 0,
                            ]),
                        );
                    }
            }
} finally {
    rmSync(dir, { recursive: true, force: true });
}
