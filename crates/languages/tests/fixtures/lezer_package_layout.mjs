// node lezer_package_layout.mjs <offline archive directory>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'lezer-layout-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch, {offline:true});
    const {lezerLanguage} = await load('@codemirror/lang-lezer');
    for (const pattern of ['@top Main { "🦀"? }', 'R { ( x }', 'A { "PAD" @unknown }\nB { y }']) {
        const doc = pattern.replace('PAD', 'x'.repeat(1025));
        const layout = tree => {
            const rows = [];
            tree.iterate({enter(n) { rows.push([n.type.id, n.from, n.to, n.tree == null]); }});
            return rows;
        };
        const rows = layout(lezerLanguage.parser.parse(doc));
        let error = null, strictTree;
        try { strictTree = lezerLanguage.parser.configure({strict:true}).parse(doc); }
        catch (e) { error = Number(/^No parse at (\d+)$/.exec(e.message)[1]); }
        if (strictTree) assert.deepEqual(layout(strictTree), rows);
        const byte = pos => Buffer.byteLength(doc.slice(0, pos));
        const bytes = rows.map(([term, from, to, packed]) => [term, byte(from), byte(to), packed]);
        const cut = doc.includes('\n') ? doc.indexOf('B {') + 1 : doc.lastIndexOf('}');
        const stages = [false, true].map(strict => {
            const parse = lezerLanguage.parser.configure({strict}).startParse(doc);
            parse.stopAt(cut);
            try {
                let tree; while (!(tree = parse.advance())) {}
                return layout(tree);
            } catch (e) { return Number(/^No parse at (\d+)$/.exec(e.message)[1]); }
        });
        const byteStages = stages.map(stage => Array.isArray(stage)
            ? stage.map(([term, from, to, packed]) => [term, byte(from), byte(to), packed]) : byte(stage));
        console.log(JSON.stringify({pattern, rows, bytes, error, byteError:error == null ? null : byte(error),
            cut, stages, byteCut:byte(cut), byteStages}));
    }
} finally { rmSync(scratch, {recursive:true, force:true}); }
