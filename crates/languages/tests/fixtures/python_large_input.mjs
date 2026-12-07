// node python_large_input.mjs <local pinned archives> > python_large_input.jsonl
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {resolve, join} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'python-large-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {pythonLanguage} = await load('@codemirror/lang-python');
    const capture = (source, strict, ranges, byte) => {
        const parser = pythonLanguage.parser.configure({strict});
        let tree;
        try { tree = parser.parse(source, [], ranges); }
        catch (error) {
            const match = /^No parse at (\d+)$/.exec(error.message);
            if (!match) throw error;
            return {offset: +match[1]};
        }
        const nodes = [];
        const origin = ranges?.[0].from ?? 0;
        const position = byte ? at => Buffer.byteLength(source.slice(0, at)) : at => at + origin;
        let depth = 0;
        tree.iterate({enter(n) {
            nodes.push([depth++, n.name, position(n.from), position(n.to)]);
        }, leave() { depth--; }});
        return {nodes};
    };
    for (const [prefix, fill, count, tail, disjoint] of [
        ['', ' ', 1048577, '', false],
        ['', ' ', 1048576, '\nprint(1)\n', false],
        ['#', '😀', 262144, '\n', false],
        ['#', 'x', 65536, '\nx =\ny = 1\n', false],
        ['#', 'x', 1048576, '\nif a\n    x =\ny = 1\n', false],
        ['> x = (\n', '!', 1048577, '1)\ny = 2\n', true],
    ]) {
        const source = prefix + fill.repeat(count) + tail;
        const ranges = disjoint ? [{from: 2, to: prefix.length}, {from: source.length - tail.length, to: source.length}] : undefined;
        const result = {prefix, fill, count, tail, strict: capture(source, true, ranges, false),
            recovering: capture(source, false, ranges, false)};
        if (ranges) result.ranges = ranges.map(r => [r.from,r.to]);
        else result.bytes = capture(source, false, undefined, true);
        console.log(JSON.stringify(result));
    }
} finally { rmSync(scratch, {recursive: true, force: true}); }
