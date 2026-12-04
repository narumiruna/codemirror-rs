// node yaml_raw_utf16.mjs <local-archive-root> > yaml_raw_utf16.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'yaml-raw-utf16-'));
try {
    const {pins, load} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    assert.equal(pins.get('@codemirror/lang-yaml').version, '6.1.3');
    assert.equal(pins.get('@lezer/yaml').version, '1.0.4');
    const {yamlLanguage} = await load('@codemirror/lang-yaml');
    const {parser} = await load('@lezer/yaml');
    const snapshot = (base, source, strict) => {
        try {
            // Raw YAML exposes the unbuffered tree, like YamlLanguage::parse.
            // The packed pin can wrap starts before the buffer base.
            const tree = base.configure({strict, bufferLength: 0}).parse(source);
            const nodes = [];
            let depth = 0;
            tree.iterate({
                enter(node) { nodes.push([depth++, node.type.id, node.name, node.from, node.to]); },
                leave() { depth--; },
            });
            return {nodes};
        } catch (error) {
            const match = /^No parse at (\d+)$/.exec(error.message);
            if (!(error instanceof SyntaxError) || !match) throw error;
            return {offset: Number(match[1])};
        }
    };
    for (const [name, source, valid] of [
        ['empty input', '', true],
        ['plain and quoted flow scalars', 'k\uD800: [\uDC00, 😀, "😀\\\uD800", \'\uDC00\'\']\']\r\n', true],
        ['quoted scalar with content CRLF and LF', 'a: "😀\r\n  \uD800\n  \uDC00"\r\nnext: ok\n', true],
        ['literal CRLF and LF with explicit indent', 'a:\r\n  b: |+2\r\n    😀\uD800\n    \uDC00x\r\n  c: yes\nnext: ok\r\n', true],
        ['folded block scalar with implicit indent', 'a: >-\n  \uD800\n  😀\uDC00\r\n\nnext: ok\n', true],
        ['plain continuation and dedent', 'top:\n  - \uD800😀\r\n    \uDC00 text\n  - next\r\nend: ok\n', true],
        ['anchors, aliases and tag URI boundary', 'a: &\uD800😀 yes\nb: *\uD800😀\nc: !test%ab\uDC00\n', true],
        ['directive, comment, and document markers', '%YAML 1.2 #😀\r\n---\na: \uD800\n...\r\n', true],
        ['comment swallowed through literal CR', '# 😀\rignored: ok\n# b\r\nk: \uDC00\n', true],
        ['lone high in directive comment', '%YAML 1.2 #\uD800😀\r\n---\na: \uD800\n...\r\n', false],
        ['explicit map and bracket key', '? [\uDC00, 😀]\n: \uD800\n[\uD800, 😀]: yes\r\n', true],
        ['invalid indicator after CRLF, LF, and a pair', 'outer:\r\n  - [\uDC00]\n  - [\uD800, 😀, @]\r\n', false],
        ['missing closer after lone unit', 'x: [😀, \uD800', false],
        ['mismatched closer and LF', 'x: {k: [😀, \uDC00}\nnext: ok\n', false],
        ['invalid control between unpaired units', 'a: \uD800\0\uDC00\r\n', false],
    ]) {
        const recovering = snapshot(yamlLanguage.parser, source, false);
        const strict = snapshot(yamlLanguage.parser, source, true);
        assert.deepEqual(recovering, snapshot(parser, source, false), name);
        assert.deepEqual(strict, snapshot(parser, source, true), name);
        assert.equal('nodes' in strict, valid, `${name}: ${JSON.stringify(strict)}`);
        assert.equal(recovering.nodes[0][4], source.length, name);
        assert.equal(recovering.nodes.some(row => row[1] === 0), !valid, name);
        const units = source.split('').map(ch => ch.charCodeAt(0));
        console.log(JSON.stringify({name, units, recovering, strict}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
