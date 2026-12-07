// node deep_glr.mjs <local-archive-root> > deep_glr.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'deep-glr-'));
function snapshot(parser, source, ranges, cutoff) {
    const parse = parser.startParse(source, [], ranges);
    if (cutoff != null) parse.stopAt(cutoff);
    let tree;
    while (!(tree = parse.advance())) {}
    const rows = [];
    let packed = '';
    let depth = 0;
    tree.iterate({
        enter(n) { rows.push([depth++, n.type.id, n.from, n.to]); packed += n.tree == null ? '1' : '0'; },
        leave() { depth--; },
    });
    return {rows, packed};
}
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const declaration = 'T1 a(T2 *b);\r\n';
    for (const [lang, source, cut, split] of [
        ['go', `var v=${'f[T]('.repeat(24)}0${')'.repeat(24)}\n`, 90, 70],
        ['cpp', declaration.repeat(32) + 'T2 e = f<T3>(g);', 18 * declaration.length, 12 * declaration.length],
    ]) {
        const {parser} = await load(`@lezer/${lang}`);
        const prefix = '@@', gap = '@@@';
        const input = prefix + source.slice(0, split) + gap + source.slice(split) + '@';
        const ranges = [{from: prefix.length, to: prefix.length + split},
            {from: prefix.length + split + gap.length, to: input.length - 1}];
        const results = [false, true].map(strict => {
            const p = parser.configure({strict});
            return {full: snapshot(p, source), stage: snapshot(p, source, undefined, cut),
                ranged: snapshot(p, input, ranges),
                rangedStage: snapshot(p, input, ranges, prefix.length + gap.length + cut)};
        });
        assert.deepEqual(results[0].full, results[1].full);
        assert.deepEqual(results[0].ranged, results[1].ranged);
        assert(!results[0].full.rows.some(r => r[1] === 0));
        const {full, ranged} = results[0];
        console.log(JSON.stringify({lang, source, cut, input, ranges, full: {rows: full.rows},
            ranged: {rows: ranged.rows}, stages: results.map(r => ({rows: r.stage.rows})),
            rangedCut: gap.length + cut, rangedStages: results.map(r => r.rangedStage),
            packed: {full: full.packed, ranged: ranged.packed, stages: results.map(r => r.stage.packed)}}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
