// node crates/parity-tests/tests/fixtures/yaml_frontmatter_utf16_brackets.mjs <local-archive-root>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'yaml-frontmatter-unit-brackets-'));
try {
    const {installed, load, pins} = pinnedModules(archives, scratch);
    // Prevent the shared loader from fetching a missing archive.
    for (const {name, version} of pins.values()) {
        const path = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(path), `missing offline archive: ${path}`);
    }
    const {EditorState, Compartment} = await load('@codemirror/state');
    const {bracketMatchingHandle, matchBrackets, syntaxTree} = await load('@codemirror/language');
    const {yamlFrontmatter, yamlLanguage} = await load('@codemirror/lang-yaml');
    const {xmlLanguage} = await load('@codemirror/lang-xml');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {NodeProp} = await load('@lezer/common');
    const configuredXml = xmlLanguage.configure({props: [bracketMatchingHandle.add({
        OpenTag: node => node.parent?.getChild('OpenTag')?.getChild('Attribute')?.getChild('AttributeValue'),
    })]});
    const configuredYaml = yamlLanguage.configure({props: [new NodeProp().add({QuotedLiteral: true})]});
    const parsers = {xml: xmlLanguage, 'xml-handle': configuredXml, yaml: yamlLanguage,
        'yaml-distinct-row': configuredYaml, json: jsonLanguage};
    const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
    const wrap = content => yamlFrontmatter({content: parsers[content]});
    const slot = new Compartment();
    const create = (doc, body) => EditorState.create({doc, extensions: slot.of(wrap(body))});
    function record(step, state, body, probes, {reset = false, edit = null} = {}) {
        const source = state.doc.toString();
        const at = (part, offset) => {
            const start = source.indexOf(part);
            assert(start >= 0 && start === source.lastIndexOf(part), part);
            return start + offset;
        };
        const matches = probes.map(([name, part, offset, dir, maxScanDistance = 0, brackets]) => {
            const pos = at(part, offset);
            const hit = matchBrackets(state, pos, dir, {maxScanDistance, brackets});
            const range = span => span ? [span.from, span.to] : null;
            return [name, pos, dir, maxScanDistance, brackets ? units(brackets) : [],
                hit ? [range(hit.start), range(hit.end), hit.matched] : null];
        });
        console.log(JSON.stringify({step, body, reset, edit, lines: state.doc.toJSON().map(units), matches}));
    }
    const header = '---\nmeta: ["(😀) ]", 😀]\n---\n';
    const body = '<root a="😀">(😀 <leaf a=")"/>\n  )</root>';
    const base = create(header + body, 'xml');
    const headChecks = [
        ['marked YAML opener skips quoted closer', '["', 0, 1, 1],
        ['marked YAML closer', '😀]\n', 3, -1, 1],
        ['header high surrogate alone', '"(😀', 2, 1, 0, '😀'],
        ['header low surrogate alone', '"(😀', 4, -1, 0, '😀'],
        ['header split forward', '"(😀', 3, 1, 0, '😀'],
        ['header split backward', '"(😀', 3, -1, 0, '😀'],
    ];
    const bodyChecks = [
        ['XML opening tag at split surrogate', 'a="😀', 4, 1, 1],
        ['marked XML closing tag', '</root>', 6, -1, 1],
        ['tag prefix before configured handle', '<root', 1, 1],
        ['body high surrogate alone', '>(😀', 2, 1, 0, '😀'],
        ['body low surrogate alone', '>(😀', 4, -1, 0, '😀'],
        ['body split', '>(😀', 3, 1, 0, '😀'],
        ['plain XML opener skips different node type', '>(😀', 1, 1],
        ['plain XML closer skips different node type', '  )</', 3, -1],
        ['plain cutoff forward', '>(😀', 1, 1, 1],
        ['plain cutoff backward', '  )</', 3, -1, 1],
    ];
    const checks = [...headChecks, ...bodyChecks];
    record('stock', base, 'xml', checks, {reset: true});
    const custom = base.update({effects: slot.reconfigure(wrap('xml-handle'))}).state;
    record('configured', custom, 'xml-handle', checks);
    function replace(state, to, insert, step, probes) {
        const next = state.update({changes: {from: 0, to, insert}}).state;
        record(step, next, 'xml-handle', probes, {edit: [to, units(insert)]});
        return next;
    }
    const withoutHeader = replace(custom, header.length, '', 'header removed', bodyChecks);
    replace(withoutHeader, 0, header.replace('meta', '鳥😀'), 'header replaced', checks);

    const across = '---\nk: "(😀"\n---\nk: "😀)"';
    const acrossChecks = [
        ['forward across direct mounts', '"(', 1, 1],
        ['backward across direct mounts', ')"', 1, -1],
        ['cross-mount cutoff', '"(', 1, 1, 1],
    ];
    for (const body of ['yaml', 'yaml-distinct-row']) {
        const state = create(across, body);
        const tree = syntaxTree(state);
        const open = tree.resolveInner(across.indexOf('('), 1).type;
        const close = tree.resolveInner(across.indexOf(')'), 1).type;
        assert.equal(open.name, 'QuotedLiteral');
        assert.equal(close.name, open.name);
        assert.equal(open === close, body === 'yaml');
        record(body, state, body, acrossChecks, {reset: true});
    }
    record('JSON body', create(header + '["😀 ]", [0]]', 'json'), 'json', [
        ['marked JSON opener skips a closer in string', '\n["', 1, 1, 1],
        ['JSON fallback splits a surrogate', '["😀', 2, 1, 0, '😀'],
    ], {reset: true});
    console.error(`Verified ${installed.size} local SHA-512 archives.`);
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
