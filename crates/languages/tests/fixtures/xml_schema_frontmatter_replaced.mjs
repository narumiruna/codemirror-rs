// node crates/languages/tests/fixtures/xml_schema_frontmatter_replaced.mjs <local-archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'xml-schema-frontmatter-replaced-'));
try {
    const {pins, installed, load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    assert.equal(pins.get('@codemirror/lang-xml').version, '6.1.0');
    assert.equal(pins.get('@codemirror/lang-yaml').version, '6.1.3');
    const {completeFromSchema, xml, xmlLanguage} = await load('@codemirror/lang-xml');
    const {yamlFrontmatter, yamlLanguage} = await load('@codemirror/lang-yaml');
    const {EditorState, Facet} = await load('@codemirror/state');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {languageDataProp, syntaxTreeAvailable} = await load('@codemirror/language');
    for (const name of [...installed.keys()].sort()) {
        const {version, integrity} = pins.get(name);
        console.error(`${name}@${version} ${integrity}`);
    }

    const elements = [{name: 'ns:root', top: true}];
    const direct = completeFromSchema(elements, []);
    const stock = xml({elements, autoCloseTags: false});
    const alternate = Facet.define();
    const replace = language => yamlFrontmatter({content: language.configure({props: [
        languageDataProp.add(type => type.isTop ? alternate : undefined),
    ]})});
    const parsers = {xml: replace(xmlLanguage), yaml: replace(yamlLanguage), bare: []};
    const header = '---\nv: 😀\n---\n';
    const start = header.length;
    const body = '<ns:r/>';
    for (const [name, parser, doc, pos, explicit] of [
        ['closing fence', 'xml', header + body, start - 2, true],
        ['body start', 'xml', header + body, start, false],
        ['tag name in body', 'xml', header + body, start + 5, false],
        ['body end', 'xml', header + '<ns:r', start + 5, false],
        ['empty XML body', 'xml', header, start, false],
        ['non-XML body', 'yaml', header + body, start + 5, true],
        ['bare editor', 'bare', header + body, start + 5, true],
    ]) {
        const state = EditorState.create({doc, extensions: [parsers[parser], stock.support, alternate.of({owner: 'body'})]});
        if (parser !== 'bare') assert(syntaxTreeAvailable(state, state.doc.length), name);
        const owner = [-1, 1].map(side => state.languageDataAt('owner', pos, side));
        for (const side of [-1, 1]) {
            assert.deepEqual(state.languageDataAt('autocomplete', pos, side), [], name);
            assert.equal(xmlLanguage.isActiveAt(state, pos, side), false, name);
        }
        const result = direct(new CompletionContext(state, pos, explicit));
        const summary = result && [result.from, result.to ?? null, result.options.map(o => o.label)];
        if (name === 'tag name in body') assert.deepEqual(summary, [15, null, ['ns:root']]);
        if (name === 'body start') assert.deepEqual(owner, [[], ['body']]);
        if (name === 'body end') assert.deepEqual(owner, [['body'], []]);
        console.log(JSON.stringify({name, parser, doc, pos, explicit, owner, direct: summary}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
