// Replay with Node and a local directory of SHA-512-pinned npm archives.
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'usage: node lezer_mounted_bracket_budget.mjs <archive directory>');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'lezer-mount-budget.'));
try {
    const {pins, load} = pinnedModules(archives, scratch);
    // The shared loader can download missing pins. This replay is local only.
    for (const {name, version} of pins.values()) {
        const path = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert.ok(existsSync(path), `missing local pin: ${path}`);
    }
    const {lezerLanguage} = await load('@codemirror/lang-lezer');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const {EditorState} = await load('@codemirror/state');
    const {matchBrackets, syntaxTree} = await load('@codemirror/language');
    Date.now = () => 0;
    for (const mode of ['markdown', 'quote', 'yaml']) {
        const host = mode === 'yaml' ? yamlFrontmatter({content: lezerLanguage})
            : markdown({codeLanguages: name => name === 'lezer' ? lezerLanguage : null});
        const body = ['R { $[ (😀', mode === 'quote' ? '>' : '', mode === 'quote' ? '> ) ] }' : ') ] }'];
        const lines = mode === 'yaml' ? ['---', 'x: y', '---', ...body, '']
            : mode === 'quote' ? ['> ```lezer', `> ${body[0]}`, ...body.slice(1), '> ```', '']
            : ['```lezer', ...body, '```', ''];
        for (const [storage, separator, delimiter] of [
            ['raw', '\n', '\r\n'], ['raw', null, '\r\n'], ['raw', '\r\n', '\r\n'],
            ['parsed', '\n', '\r\n'], ['parsed', '\r\n', '\r\n'], ['parsed', '|', '|'],
        ]) {
            const source = lines.join(delimiter);
            const state = EditorState.create({doc: source, extensions: [host,
                separator == null ? [] : EditorState.lineSeparator.of(separator)]});
            const doc = state.doc.toString();
            const native = storage === 'raw' ? source : doc;
            const byte = pos => Buffer.byteLength((storage === 'raw' && delimiter === '\r\n' && separator !== '\n'
                ? doc.slice(0, pos).replaceAll('\n', '\r\n') : native.slice(0, pos)));
            const open = doc.indexOf('('), close = doc.indexOf(')');
            const tree = syntaxTree(state);
            assert.equal(tree.resolveInner(open, 1).name, 'CharSet');
            assert.equal(tree.resolveInner(close + 1, -1).name, 'CharSet');
            if (mode === 'quote') {
                const hole = doc.indexOf('>', open);
                assert.notEqual(tree.resolveInner(hole, 1).name, 'CharSet');
            }
            const range = r => r ? [byte(r.from), byte(r.to)] : null;
            const probes = [];
            const limits = [1, 2, 3, 4, 5, 6, 7, 8, 9, 0];
            for (const [pos, dir] of [[open, 1], [close + 1, -1]]) {
                let cursor = state.doc.iterRange(pos, dir === 1 ? state.doc.length : 0);
                const chunks = [];
                while (!cursor.next().done) chunks.push(cursor.value);
                const hits = limits.map(maxScanDistance => {
                    const hit = matchBrackets(state, pos, dir, {maxScanDistance});
                    return hit ? [range(hit.start), range(hit.end), hit.matched] : null;
                });
                probes.push({pos: byte(pos), dir, chunks, hits});
            }
            console.log(JSON.stringify({mode, storage, separator, source, limits, probes}));
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
