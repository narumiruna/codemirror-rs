// node crates/languages/tests/fixtures/java_utf16_job.mjs <local-archive-root>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'java-utf16-job-'));
const units = s => Array.from({length:s.length}, (_, i) => s.charCodeAt(i));
function stage(parser, source, cutoff) {
    const partial = parser.startParse(source);
    if (cutoff < source.length) partial.stopAt(cutoff);
    try {
        let tree;
        while (!(tree = partial.advance())) {}
        let depth = 0;
        const nodes = [];
        tree.iterate({enter(n) { nodes.push([depth++,n.type.id,n.name,n.from,n.to]); }, leave() { depth--; }});
        return {nodes};
    } catch (error) {
        const match = /^No parse at (\d+)$/.exec(error.message);
        if (!(error instanceof SyntaxError) || !match) throw error;
        return {offset:Number(match[1])};
    }
}

try {
    const {pins, load} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        const path = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(path), `missing offline archive: ${path}`);
    }
    const {javaLanguage} = await load('@codemirror/lang-java');
    const {parser} = await load('@lezer/java');
    for (const top of ['Program', 'ClassContent']) for (const strict of [false, true]) {
        const raw = parser.configure({top,strict});
        const language = javaLanguage.configure({top,strict}).parser;
        const wrap = content => top === 'Program' ? `class A {${content}}` : content;
        const source = '// 😀\r\n' + wrap('String s = "😀";\r int longName = 1;');
        const malformed = wrap('String s = "😀";\r\n int a\ud800b = @;');
        const check = (text, at) => {
            const result = stage(raw, text, at);
            assert.deepEqual(stage(language, text, at), result);
            return result;
        };
        for (const [name, text, cutoffs] of [
            ['empty', '', [0]],
            ['units through CRLF and pairs', source, [0,3,4,5,6,7,source.indexOf('String'),
                source.lastIndexOf('😀') + 1,source.indexOf('longName') + 2, source.length]],
            ['live error after a pair', malformed, [0,malformed.indexOf('😀') + 1,
                malformed.indexOf('\n'),malformed.indexOf('\ud800'),malformed.indexOf('@'),malformed.length]],
        ]) {
            console.log(JSON.stringify({top,strict,name,units:units(text),stages:cutoffs.map(at => [at,check(text,at)])}));
        }
        const prefix = wrap('String s = "😀"; ' + ' '.repeat(12) + 'int old = 1;');
        const next = prefix.replace('old = 1', 'newName = 2');
        const stop = prefix.indexOf(';') + 1;
        const unchanged = prefix.indexOf('old');
        console.log(JSON.stringify({top,strict,name:'unread tail',before:units(prefix),after:units(next),stop,unchanged,
            staged:check(prefix,stop),complete:check(next,next.length)}));
    }
} finally {
    rmSync(scratch, {recursive:true,force:true});
}
