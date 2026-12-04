// node markdown_unit_yaml.mjs <offline-archive-root> > markdown_unit_yaml.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide a directory of pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'markdown-unit-yaml.'));
const bounds = ({from, to}) => [from, to];
const units = text => text.split('').map(ch => ch.charCodeAt(0));
const emit = row => console.log(JSON.stringify(row));

try {
    const {pins, installed, load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {parser} = await load('@lezer/yaml');
    const {yamlLanguage} = await load('@codemirror/lang-yaml');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {IterMode, NodeProp} = await load('@lezer/common');
    const {defineLanguageFacet, languageDataProp, syntaxTree} = await load('@codemirror/language');
    const {EditorState, Text} = await load('@codemirror/state');
    emit({packages: [...installed.keys()].sort().map(name => {
        const {version, integrity, commit} = pins.get(name);
        return {name, version, integrity, commit};
    })});

    function nodes(tree, origin) {
        const rows = [];
        let depth = 0;
        tree.iterate({enter(node) {
            rows.push([depth++, node.type.id, node.name, origin + node.from, origin + node.to]);
        }, leave() { depth--; }});
        return rows;
    }
    // A string-backed pin can cache across a range boundary during lookbehind.
    // End each chunk at its range boundary without changing source coordinates.
    function selectedChunks(source, ranges) {
        return {length: source.length, lineChunks: false,
            chunk(from) {
                if (from === source.length) return '';
                const range = ranges.find(range => range.from <= from && from < range.to);
                // Recovery may request a chunk at a left seam. Supply one
                // inert unit instead of exposing the excluded text.
                return range ? source.slice(from, range.to) : '\0';
            },
            read(from, to) {
                assert(ranges.some(range => range.from <= from && to <= range.to),
                    `excluded read at ${from}..${to}`);
                return source.slice(from, to);
            }};
    }
    function snapshot(base, input, ranges, strict) {
        try {
            // Native YAML exposes unbuffered ranges, including leading comments.
            return nodes(base.configure({strict, bufferLength: 0}).parse(input, [], ranges), ranges[0].from);
        } catch (error) {
            const match = /^No parse at (\d+)$/.exec(error.message);
            if (!(error instanceof SyntaxError) || !match) throw error;
            return {error: +match[1]};
        }
    }
    for (const [name, parts, gap = '>@\0\udc00\r\n'] of [
        ['document markers end before gaps', ['-', '--', '\nkey: \ud800\r', '\n..', '.', '\n']],
        ['quoted key, split surrogate pair, and inline lookbehind', ['"\ud83d', '\ude00": [\udc00 # ignored\r', '\n  , v]\n']],
        ['sequence continuation after a split mark', ['top:\n  - 1\n  -', ' 2\n  - 3\nnext: yes']],
        ['explicit map continuation after a split mark', ['top:\n  ? a\n  : one\n  ?', ' b\n  : two\nnext: yes']],
        ['mapping lookbehind after a split key', ['top:\n  first: ok\n  sec', 'ond: yes\nnext: ok']],
        ['literal header and content cross gaps', ['x: |+', '2\r', '\n  \ud800\r\n  b', '\nnext: yes']],
        ['leading comment into implicit map', ['# \udc00\n', 'key: yes']],
        ['quoted-key scan cap uses source offsets', ['"a', 'b": c'], '\0'.repeat(1021)],
        ['strict error in selected text', ['k: [\ud800, 😀, ', '@', ']']],
        ['strict error at selected EOF', ['k: [', '\ud800']],
    ]) {
        let source = '😀\ud800#';
        const ranges = parts.map(part => {
            const from = source.length;
            source += part + gap;
            return {from, to: from + part.length};
        });
        const input = selectedChunks(source, ranges);
        const strict = snapshot(yamlLanguage.parser, input, ranges, true);
        const permissive = snapshot(yamlLanguage.parser, input, ranges, false);
        assert.deepEqual(strict, snapshot(parser, input, ranges, true), name);
        assert.deepEqual(permissive, snapshot(parser, input, ranges, false), name);
        emit({name, raw: {units: units(source), ranges: ranges.map(bounds), strict, permissive}});
    }

    // The unmodified string-backed pin sees the excluded LF after the second
    // dash as a fresh line. The native parser must not read that LF.
    const leak = ' - a\n -\n b';
    const ranges = [[0, 5], [5, 7], [8, 10]].map(([from, to]) => ({from, to}));
    const input = selectedChunks(leak, ranges);
    const strict = snapshot(parser, input, ranges, true);
    assert(Array.isArray(strict));
    assert.deepEqual(snapshot(parser, leak, ranges, true), {error: 9});
    assert.deepEqual(snapshot(parser, leak.replace('-\n b', '-  b'), ranges, true), strict);
    emit({name: 'lookbehind must not see an excluded LF', raw: {units: units(leak),
        ranges: ranges.map(bounds), strict, permissive: snapshot(parser, input, ranges, false)}});

    const facet = defineLanguageFacet({probe: 'yaml'});
    const named = yamlLanguage.configure({strict: true, bufferLength: 0,
        props: [languageDataProp.add({Stream: facet})]});
    const stock = yamlLanguage.configure({bufferLength: 0});
    function md(codeLanguages) {
        return markdown({codeLanguages, defaultCodeLanguage: stock}).language;
    }
    const mounted = md(word => word === 'yaml' ? named : null);
    const omitted = markdown({codeLanguages: word => word === 'other' ? stock : null}).language;
    function editor(language, source) {
        return EditorState.create({doc: Text.of(source.split('\n')), extensions: [language]});
    }
    function capture(language, source) {
        const overlays = [];
        const tree = syntaxTree(editor(language, source));
        assert.equal(tree.length, source.length);
        tree.iterate({mode: IterMode.IgnoreMounts, enter(node) {
            const mount = node.tree?.prop(NodeProp.mounted);
            if (!mount) return;
            const ranges = mount.overlay.map(({from, to}) => [node.from + from, node.from + to]);
            assert.deepEqual(ranges, node.node.getChildren('CodeText').map(bounds));
            overlays.push({kind: node.name, host: bounds(node), ranges,
                nodes: nodes(mount.tree, ranges[0][0]), named: mount.tree.type.prop(languageDataProp) === facet});
        }});
        return overlays;
    }
    const source = ['Intro 😀\ud800', '', '> ```yaml\ufeffopts', '> k: |2',
        '>   \udc00😀', '>   second', '> flow: [one,', '>   two]', '> ...', '> ```', '',
        '- ```other', '  outer:', '    - "\udc00', '      😀"', '  ```'].join('\n');
    const overlays = capture(mounted, source);
    assert.deepEqual(overlays.map(overlay => overlay.kind), ['FencedCode', 'FencedCode']);
    assert(overlays[0].ranges.length > 2 && overlays[1].ranges.length > 2);
    emit({name: 'quoted and list fences', source: units(source), overlays});

    const broken = source.replace('  two]', '  @]');
    assert.throws(() => editor(mounted, broken), {name: 'SyntaxError', message: `No parse at ${broken.indexOf('@')}`});
    // The pin throws from the parent. Disable only the failing mount for
    // the omission oracle.
    const surviving = capture(omitted, broken);
    assert.equal(surviving.length, 1);
    emit({name: 'strict failure omits only the selected YAML overlay', source: units(broken), overlays: surviving});

    const indented = '    a: default';
    emit({name: 'indented default', source: units(indented), overlays: capture(mounted, indented)});
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
