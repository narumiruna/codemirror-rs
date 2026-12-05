// node crates/parity-tests/tests/fixtures/yaml_frontmatter_utf16_presence.mjs <local-archive-root>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, readFileSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'unit-yaml-frontmatter-presence-'));
const now = Date.now;
try {
    const {load, pins} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        const path = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(path), `missing offline archive: ${path}`);
    }
    const {yamlFrontmatter, yamlLanguage} = await load('@codemirror/lang-yaml');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {xmlLanguage} = await load('@codemirror/lang-xml');
    const {Compartment, EditorState, Prec, Text} = await load('@codemirror/state');
    const {languageDataProp} = await load('@codemirror/language');
    const xmlWithData = data => xmlLanguage.configure({props:[
        languageDataProp.add(type => type.isTop ? data : undefined),
    ]});
    const bodies = {json:jsonLanguage, xml:xmlLanguage, yaml:yamlLanguage,
        'xml-yaml-data':xmlWithData(yamlLanguage.data), 'xml-no-data':xmlWithData(null)};
    const {lines} = JSON.parse(readFileSync(new URL('./yaml_frontmatter_utf16_state.jsonl', import.meta.url), 'utf8').split('\n')[0]);
    Date.now = () => 1;
    const slot = new Compartment(), higher = new Compartment();
    const wrap = language => yamlFrontmatter({content:language});
    const initial = EditorState.create({doc:Text.of(lines.map(line => String.fromCharCode(...line))),
        extensions:[slot.of(wrap(jsonLanguage)), Prec.high(higher.of([]))]});
    let state = initial;
    function record(name, operation = null, value = null) {
        if (operation === 'body') state = state.update({effects:slot.reconfigure(wrap(bodies[value]))}).state;
        if (operation === 'higher') state = state.update({effects:higher.reconfigure(value === null ? [] : bodies[value])}).state;
        if (operation === 'edit') {
            const [from,to,insert] = value;
            state = state.update({changes:{from,to,insert}}).state;
        }
        if (operation === 'retained') state = initial;
        const languages = [yamlLanguage, jsonLanguage, xmlLanguage];
        const regions = languages.map(language => language.findRegions(state).map(({from,to}) => [from,to]));
        const presence = languages.map(language => [-1,1].map(side =>
            Array.from({length:state.doc.length + 1}, (_, pos) => pos)
                .filter(pos => language.isActiveAt(state, pos, side))));
        console.log(JSON.stringify({name, operation, value, regions, presence}));
    }
    record('initial');
    record('shift body via header edit', 'edit', [10,10,'新']);
    record('XML body', 'body', 'xml');
    record('higher whole-document XML', 'higher', 'xml');
    record('restore mounted XML', 'higher');
    record('XML body with YAML root data', 'body', 'xml-yaml-data');
    record('higher XML with YAML root data', 'higher', 'xml-yaml-data');
    record('restore mounted alternate root data', 'higher');
    record('XML body without root data', 'body', 'xml-no-data');
    record('empty header and body without root data', 'edit', [0,state.doc.length,'---\n---\n']);
    record('empty header and stock XML body', 'body', 'xml');
    record('two empty YAML mounts', 'body', 'yaml');
    record('retained initial', 'retained');
} finally {
    Date.now = now;
    rmSync(scratch, {recursive:true, force:true});
}
