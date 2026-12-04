// node crates/parity-tests/tests/fixtures/xml_utf16_job.mjs <local-archive-root>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'xml-utf16-job-'));
const units = text => text.split('').map(unit => unit.charCodeAt(0));
const emit = row => console.log(JSON.stringify(row));

function snapshot(partial) {
    try {
        let tree;
        while (!(tree = partial.advance())) {}
        const rows = [];
        let depth = 0;
        tree.iterate({
            enter(node) { rows.push([depth++, node.type.id, node.name, node.from, node.to]); },
            leave() { depth--; },
        });
        return {rows};
    } catch (error) {
        const match = /^No parse at (\d+)$/.exec(error.message);
        if (!(error instanceof SyntaxError) || !match) throw error;
        return {offset: Number(match[1])};
    }
}

try {
    const {pins, load} = pinnedModules(archives, scratch);
    // The loader checks SHA-512. Require all archives locally to forbid downloads.
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    for (const [name, version] of [['@lezer/xml', '1.0.6'], ['@lezer/lr', '1.4.13'],
        ['@lezer/common', '1.5.7'], ['@codemirror/lang-xml', '6.1.0']]) {
        assert.equal(pins.get(name).version, version);
    }
    const {parser} = await load('@lezer/xml');
    const {xmlLanguage} = await load('@codemirror/lang-xml');
    const before = '<😀 a="x\r\n😀">\r<child>😀&amp;<!--\uD800😀\uDC00--><![CDATA[\uDC00]]></child><tail>old</tail></😀>';
    const stop = before.indexOf('😀&amp;') + 1;
    const tail = before.indexOf('old');
    const after = before.replace('old', '<!--\uDC00🦀\uD800--><new/>');
    const comment = before.indexOf('<!--');
    const bad = '<😀>\r\n<!--\uD800😀\uDC00-->😀&broken</😀>';
    const badAt = bad.indexOf('&');
    for (const strict of [false, true]) {
        const raw = parser.configure({strict, bufferLength: 0});
        const configured = xmlLanguage.configure({strict, bufferLength: 0}).parser;
        const check = (source, at) => {
            const parse = p => {
                const partial = p.startParse(source);
                if (at < source.length) partial.stopAt(at);
                return snapshot(partial);
            };
            const expected = parse(raw);
            assert.deepEqual(parse(configured), expected);
            return expected;
        };
        const stage = (name, source, cutoffs) => emit({name, strict, units: units(source),
            stages: cutoffs.map(at => [at, check(source, at)])});
        stage('empty', '', [0]);
        stage('nested tags, raw breaks and delimited units', before,
            [0, 2, before.indexOf('\r') + 1, stop, comment + 4, comment + 6, tail, before.length]);
        if (strict) {
            // Only pin the refusal. Malformed permissive recovery is not a parity claim.
            assert.deepEqual(check(bad, bad.length), {offset: badAt});
            stage('strict fault after pairs and lone units', bad, [0, badAt - 1, bad.length]);
        }
        emit({name: 'edit', strict, before: units(before), after: units(after), stop, tail,
            prefix: check(before, stop), complete: check(after, after.length)});
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
