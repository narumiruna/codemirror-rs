// node wast_utf16.mjs <local-archive-root> > wast_utf16.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'wast-utf16-'));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));

function parse(parser, source, cutoff = null) {
    try {
        let tree;
        if (cutoff === null) {
            tree = parser.parse(source);
        } else {
            const job = parser.startParse(source);
            job.stopAt(cutoff);
            while (!(tree = job.advance())) {}
        }
        const rows = [];
        let depth = 0;
        tree.iterate({
            enter(n) { rows.push([depth++, n.type.id, n.name, n.from, n.to]); },
            leave() { depth--; },
        });
        return {rows};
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
    const {wastLanguage} = await load('@codemirror/lang-wast');
    const valid = ';; 😀\r\n(func $f (result i32) "😀\\\ud800" (; cr\r\n ;))\r\n(i64.const 0)';
    const tail = valid.lastIndexOf('0');
    const changed = valid.slice(0, tail) + '317)\r\n(func $other (result i8))';
    const stop = valid.indexOf('(i64.const');
    for (const strict of [false, true]) {
        const parser = wastLanguage.configure({strict}).parser;
        for (const [name, source] of [
            ['empty', ''],
            ['escaped quotes before a lone low surrogate and a valid string',
                '"\\'.repeat(24) + 'x\udc00(ok "closed")'],
            ['failed string ending on a lone high surrogate before a valid string',
                '"a\\'.repeat(18) + 'x\ud800("ok")'],
            ['mixed endings and escaped lone surrogate', valid],
            ['raw sole CR in line comment', ';; 😀\r(hidden)\r\n (i32.const 0)'],
            ['lone high and low surrogates outside tokens', '(func \ud800 \udc00)'],
            ['pair outside a token', '(func 😀)'],
            ['unescaped lone units in block and line comments', ';; \ud800😀\udc00\r\n(; 😀\ud800 ;)'],
            ['unclosed comment with pair', '(; 🦀 (i64.const 0) '],
            ['missing closer after a pair', '(func (export "😀")'],
        ]) {
            const pair = source.indexOf('😀');
            const stops = [...new Set([0, 1, 3, 5, pair + 1, pair + 2, source.length])]
                .filter(at => at <= source.length).sort((a, b) => a - b);
            const direct = parse(parser, source);
            const stages = stops.map(stop => [stop, parse(parser, source, stop)]);
            assert.deepEqual(stages.at(-1)[1], direct);
            console.log(JSON.stringify({name, strict, units: units(source), direct, stages}));
        }
        console.log(JSON.stringify({name: 'tail edit', strict, before: units(valid), after: units(changed), stop, tail,
            prefix: parse(parser, valid, stop), complete: parse(parser, changed)}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
