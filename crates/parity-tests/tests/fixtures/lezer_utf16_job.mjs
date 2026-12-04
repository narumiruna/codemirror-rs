// node lezer_utf16_job.mjs <local-archive-root> > lezer_utf16_job.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'lezer-utf16-job-'));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));

function stage(parser, source, stop) {
    const parse = parser.startParse(source);
    parse.stopAt(stop);
    try {
        let tree;
        while (!(tree = parse.advance())) {}
        const nodes = [];
        let depth = 0;
        tree.iterate({
            enter(node) { nodes.push([depth++, node.type.id, node.name, node.from, node.to]); },
            leave() { depth--; },
        });
        return {nodes};
    } catch (error) {
        if (!(error instanceof SyntaxError)) throw error;
        const match = /^No parse at (\d+)$/.exec(error.message);
        assert(match, error.message);
        return {offset: Number(match[1])};
    }
}

try {
    const {pins, load} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    const {parser} = await load('@lezer/lezer');
    const {lezerLanguage} = await load('@codemirror/lang-lezer');
    const src = "// 😀\r\n@top Main { '😀\\\ud800' @digit+ }\n@external propSource p from 'old'";
    const stop = src.indexOf('propSource');
    const tail = src.indexOf('old');
    const next = src.slice(0, tail) + "new'\r\n@local tokens { Word { @asciiLetter+ } }";
    for (const strict of [false, true]) {
        const grammar = parser.configure({strict});
        const language = lezerLanguage.configure({strict}).parser;
        const check = (text, cutoff) => {
            const result = stage(grammar, text, cutoff);
            assert.deepEqual(stage(language, text, cutoff), result);
            return result;
        };
        for (const [name, source, stops] of [
            ['empty', '', [0]],
            ['raw CRLF, specialized words, and escaped lone unit', src,
                [0, src.indexOf('😀') + 1, src.indexOf('\n'), src.indexOf('Main'), src.lastIndexOf('😀') + 1,
                    src.indexOf('\ud800'), src.indexOf('@digit') + 2, stop, stop + 1, tail - 1, src.length]],
            ['unexpected token after a pair', "Main { '😀' ] X }", null],
            ['unfinished literal', "@top Main { '😀\\\udc00", [4, 14, 15, 16, 18, 20]],
        ]) {
            const cutoffs = stops ?? [...Array(source.length + 1).keys()];
            if (!cutoffs.includes(source.length)) cutoffs.push(source.length);
            const stages = cutoffs.filter(at => at <= source.length).map(at => [at, check(source, at)]);
            console.log(JSON.stringify({name, strict, units: units(source), stages}));
        }
        console.log(JSON.stringify({name: 'tail edit', strict, before: units(src), after: units(next), stop, tail,
            prefix: check(src, stop), complete: check(next, next.length)}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
