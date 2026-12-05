// node crates/languages/tests/fixtures/json_unit_ranges.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'codemirror-json-ranges.'));
const units = text => Array.from({length: text.length}, (_, at) => text.charCodeAt(at));
const input = [
    ['one token crosses two gaps', '#![tr~~~u~~~e]#?', [[2, 5], [8, 9], [12, 14]]],
    ['closing token ends after a gap before skipped whitespace', '#![0]~~~  #?', [[2, 5], [8, 10]]],
    ['failed number suffix', '#![1~~~e]#?', [[2, 4], [7, 9]]],
    ['one recovery step stops before the gap', '#![t~~~]#?', [[2, 4], [7, 8]]],
    ['delete a named token from the raw position', '#![t~~~:]#?', [[2, 4], [7, 9]]],
    ['insert a property name at the left edge of the gap', '#!{"~~~:0}#?', [[2, 4], [7, 10]]],
    ['cut the recovered child before a gap', '#![{t~~~]#?', [[2, 5], [8, 9]]],
    ['exclude only the low surrogate', '#![😀]#?', [[2, 4], [5, 6]]],
    ['join a surrogate pair inside a token', '#!["\ud83d~~~\ude00"]#?', [[2, 5], [8, 11]]],
    ['empty input range list', 'ignored', []],
    ['one empty range', 'ignored', [[3, 3]]],
    ['empty first and last ranges keep their coordinates', '#![0]#?', [[1, 1], [2, 5], [6, 6]]],
    ['adjacent ranges do not change the geometry', '#![0]#?', [[2, 3], [3, 4], [4, 5]]],
];
for (const [name, start, left, gap, right, end] of [
    ['wide prefix and gap inside a string', '🦀#', '["é', '🛑\r\n', '😀",true]', '界'],
    ['wide error and excluded CRLF', 'é#', '[😀x', '界\r\n', ':0]', '🛑'],
]) {
    const seam = start.length + left.length;
    const second = seam + gap.length;
    input.push([name, start + left + gap + right + end,
        [[start.length, seam], [second, second + right.length]]]);
}
for (const gap of [22, 23])
    input.push([`lookahead margin ${gap}`, '#![x"a' + '~'.repeat(gap) + 'x]#?', [[2, 6], [6 + gap, 8 + gap]]]);
for (const gap of [2, 3])
    input.push([`recovery branch ${gap}`, '#!x' + '~'.repeat(gap) + 'eee,}}#?', [[2, 3], [3 + gap, 9 + gap]]]);
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {parser} = await load('@lezer/json');
    const strict = parser.configure({strict: true});
    function run(handle, text, ranges, stop) {
        try {
            const parse = handle.startParse(text, [], ranges);
            if (stop !== undefined) parse.stopAt(stop);
            let tree;
            while (!(tree = parse.advance())) {}
            let depth = 0;
            const rows = [];
            tree.iterate({
                enter(node) { rows.push([depth++, node.name, node.from, node.to]); },
                leave() { depth--; },
            });
            assert.equal(depth, 0);
            return rows;
        } catch (error) {
            assert(error instanceof SyntaxError);
            return {error: +/^No parse at (\d+)$/.exec(error.message)[1]};
        }
    }
    for (const [name, source, pairs] of input) {
        const ranges = pairs.map(([from, to]) => ({from, to}));
        const origin = pairs[0]?.[0] ?? 0, end = pairs.at(-1)?.[1] ?? origin;
        const stages = [];
        for (let at = origin; at <= end; at++) {
            stages.push({cutoff: at - origin, recover: run(parser, source, ranges, at),
                strict: run(strict, source, ranges, at)});
        }
        const recovering = run(parser, source, ranges), checked = run(strict, source, ranges);
        const splitsPair = at => /[\ud800-\udbff]/.test(source[at - 1] ?? '')
            && /[\udc00-\udfff]/.test(source[at] ?? '');
        const encoder = new TextEncoder();
        const byteAt = at => encoder.encode(source.slice(0, at - Number(splitsPair(at)))).length;
        const relativeByte = at => byteAt(at + origin) - byteAt(origin);
        const byteResult = result => Array.isArray(result)
            ? result.map(([depth, name, from, to]) => [depth, name, relativeByte(from), relativeByte(to)])
            : {error: byteAt(result.error)};
        const bytes = source.isWellFormed() && pairs.flat().every(at => !splitsPair(at))
            ? {ranges: pairs.map(pair => pair.map(byteAt)), recover: byteResult(recovering), strict: byteResult(checked)}
            : undefined;
        console.log(JSON.stringify({name, units: units(source), ranges: pairs,
            recover: recovering, strict: checked, stages, bytes}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
