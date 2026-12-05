// node crates/parity-tests/tests/fixtures/lezer_yaml_bracket_syntax.mjs <archive-root>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const archives = resolve(process.argv[2]);
const root = mkdtempSync(join(tmpdir(), 'lezer-yaml-bracket-syntax-'));
try {
    const {load, pins} = pinnedModules(archives, root);
    for (const {name, version} of pins.values()) {
        const path = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert.ok(existsSync(path), `missing local pin: ${path}`);
    }
    const {EditorState} = await load('@codemirror/state');
    const {matchBrackets, syntaxTree} = await load('@codemirror/language');
    const {lezerLanguage} = await load('@codemirror/lang-lezer');
    const {yamlFrontmatter} = await load('@codemirror/lang-yaml');
    Date.now = () => 0;
    const cases = [
        {name: 'pair ignores literal opener', lines: ['R { ( "😀(" A ) }']},
        {name: 'pair ignores literal closer', lines: ['R { ( ")" (A) B ) }']},
        {name: 'plain match checks token type', lines: ['R { $[(] A ")" }']},
        {name: 'plain match stays inside a token', lines: ['R { $[(😀)] }']},
        {name: 'marked delimiters under explicit LF', separator: '\n', newline: '\r\n', lines: ['R { ( "😀("', 'A', ') }']},
    ];
    for (const {name, lines, separator = null, newline = '\n'} of cases) {
        const source = ['---', 'head: [a, b]', '---', ...lines, ''].join(newline);
        const state = EditorState.create({doc: source, extensions: [yamlFrontmatter({content: lezerLanguage}),
            separator == null ? [] : EditorState.lineSeparator.of(separator)]});
        const doc = state.doc.toString();
        assert.equal(doc, source);
        const byte = pos => Buffer.byteLength(doc.slice(0, pos));
        const probes = [];
        const encode = r => r ? [byte(r.from), byte(r.to)] : null;
        for (let pos = 0; pos <= doc.length; pos++) {
            if (pos && /[\ud800-\udbff]/u.test(doc[pos - 1]) && /[\udc00-\udfff]/u.test(doc[pos])) continue;
            if (!'()[]{}'.includes(doc[pos]) && !'()[]{}'.includes(doc[pos - 1])) continue;
            const hit = matchBrackets(state, pos, -1) || (pos > 0 && matchBrackets(state, pos - 1, 1)) ||
                matchBrackets(state, pos, 1) || (pos < doc.length && matchBrackets(state, pos + 1, -1));
            const node = syntaxTree(state).resolveInner(pos, doc[pos - 1] && '()[]{}'.includes(doc[pos - 1]) ? -1 : 1);
            probes.push({pos: byte(pos), node: node.name,
                hit: hit ? [encode(hit.start), encode(hit.end), hit.matched] : null});
        }
        assert.ok(probes.some(p => p.node === 'Literal' || p.node === 'CharSet'), name);
        console.log(JSON.stringify({name, source, separator, probes}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
