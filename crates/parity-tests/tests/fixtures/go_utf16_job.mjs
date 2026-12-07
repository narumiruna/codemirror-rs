// node crates/parity-tests/tests/fixtures/go_utf16_job.mjs <local-archive-root>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'go-utf16-job-'));
const units = source => Array.from({length: source.length}, (_, i) => source.charCodeAt(i));

function snapshot(parser, source, stop) {
    const parse = parser.startParse(source);
    parse.stopAt(stop);
    try {
        let tree;
        while (!(tree = parse.advance())) {}
        const rows = [];
        let depth = 0;
        tree.iterate({
            enter(node) { rows.push([depth++, node.type.id, node.name, node.from, node.to]); },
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
    // The pin loader checks SHA-512. Do not allow its download fallback.
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    const {parser} = await load('@lezer/go');
    const {goLanguage} = await load('@codemirror/lang-go');
    const before = 'package p\r\nfunc f() {\r\n\tx++ \t// 😀\r\n\treturn\r\n}\r\nvar s = "old"';
    const tail = before.indexOf('old');
    const after = before.slice(0, tail) + '🦀"\r\n/*\ud800\udc01\udc00*/\r\nvar y = 2  ';
    const split = before.indexOf('😀') + 1;
    const slash = before.indexOf('//');
    const broken = '/*\ud800😀\udc00*/\r\npackage 😀\r\nvar x = 1';
    const nameStart = broken.lastIndexOf('😀');
    const invalid = '/*😀*/\r\npackage \ud800\r\nvar x = 1';
    const lone = invalid.indexOf('\ud800');
    const repairs = 'package p\nvar x = 1\n' + ('var v = ' + 'f['.repeat(8) + '\n').repeat(32);
    for (const strict of [false, true]) {
        const raw = parser.configure({strict});
        const handle = goLanguage.configure({strict}).parser;
        const check = (source, stop) => {
            const result = snapshot(raw, source, stop);
            assert.deepEqual(snapshot(handle, source, stop), result);
            return result;
        };
        for (const [name, source, cutoffs] of [
            ['empty', '', [0]],
            ['repeated broken type arguments', repairs, [repairs.length]],
            ['semicolon context and token overrun', before,
                [0, before.indexOf('\r') + 1, before.indexOf('++'), slash - 1, slash, split, split + 1,
                    before.indexOf('return') + 6, before.indexOf('}'), before.length - 1, before.length]],
            ['unpaired comment units and a paired name', broken,
                [0, broken.indexOf('😀') + 1, nameStart - 1, nameStart, nameStart + 1, nameStart + 2, broken.length]],
            ['live strict error after a pair', invalid, [lone - 1, lone, lone + 1, invalid.length]],
        ]) {
            const stages = cutoffs.map(stop => [stop, check(source, stop)]);
            console.log(JSON.stringify({name, strict, units: units(source), stages}));
        }
        console.log(JSON.stringify({name: 'edit', strict, before: units(before), after: units(after),
            stop: before.indexOf('++'), slash, tail, prefix: check(before, before.indexOf('++')),
            complete: check(after, after.length)}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
