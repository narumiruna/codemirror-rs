// node crates/parity-tests/tests/fixtures/yaml_frontmatter_utf16_state.mjs <local-archive-root>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'unit-yaml-frontmatter-state-'));
const units = s => Array.from({length:s.length}, (_, i) => s.charCodeAt(i));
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
    const {Compartment, EditorState, Prec} = await load('@codemirror/state');
    const {selectParentSyntax} = await load('@codemirror/commands');
    const {IterMode, NodeProp} = await load('@lezer/common');
    const {highlightTree, tags} = await load('@lezer/highlight');
    const names = new Map(Object.entries(tags).map(([name, tag]) => [tag, name]));
    names.set(tags.definition(tags.propertyName), 'definition(propertyName)');
    names.set(tags.special(tags.string), 'special(string)');
    const {syntaxTree} = await load('@codemirror/language');
    Date.now = () => 1;
    const slot = new Compartment(), higher = new Compartment();
    const wrap = language => yamlFrontmatter({content:language});
    const initial = EditorState.create({doc:'---\nname: 舟😀\n---\n{"a":"\ud800"}', extensions:[
        slot.of(wrap(jsonLanguage)), Prec.high(higher.of([])),
        yamlLanguage.data.of({mountProbe:'yaml'}), jsonLanguage.data.of({mountProbe:'json'}),
        xmlLanguage.data.of({mountProbe:'xml'}),
    ]});
    let state = initial, attachment = 'json';
    const patch = (operation, values) => {
        if (operation === 'select') state = state.update({selection:{anchor:values}}).state;
        if (operation === 'replace') {
            const [from,to,insert] = values;
            state = state.update({changes:{from,to,insert}}).state;
        }
        if (operation === 'wrapper') {
            attachment = values;
            const body = {xml:xmlLanguage, json:jsonLanguage, strict:jsonLanguage.configure({strict:true})}[values];
            state = state.update({effects:slot.reconfigure(wrap(body))}).state;
        }
        if (operation === 'override') state = state.update({effects:higher.reconfigure(values ? xmlLanguage : [])}).state;
    };
    function record(name, operation = null, values = null) {
        const mounts = [];
        syntaxTree(state).iterate({mode:IterMode.IgnoreMounts, enter(n) {
            if (n.tree?.prop(NodeProp.mounted)) mounts.push([n.name,n.from,n.to]);
        }});
        const metadata = Array.from({length:state.doc.length + 1}, (_, pos) => [-1,1].map(side =>
            state.languageDataAt('mountProbe', pos, side)));
        const highlights = [];
        highlightTree(syntaxTree(state), {style:list => list.map(tag => {
            assert(names.has(tag), 'unknown highlight tag');
            return names.get(tag);
        }).join(' ') || null}, (from,to,tags) => highlights.push([from,to,tags]));
        const parents = Array.from({length:state.doc.length + 1}, (_, pos) => {
            const select = (anchor, head) => {
                const at = state.update({selection:{anchor, head}}).state;
                let next = null;
                const handled = selectParentSyntax({state:at, dispatch(tr) {
                    assert.equal(tr.docChanged, false);
                    const {anchor,head} = tr.newSelection.main;
                    next = [anchor,head];
                }});
                assert.equal(handled, next !== null);
                return next;
            };
            return [select(pos,pos), select(Math.min(pos + 1,state.doc.length),pos)];
        });
        console.log(JSON.stringify({name, operation, values, attachment, lines:state.doc.toJSON().map(units), mounts, metadata, highlights, parents}));
    }
    const step = (name, operation, values) => { patch(operation, values); record(name, operation, values); };
    record('initial');
    step('selection only', 'select', 12);
    step('shift body via header edit', 'replace', [10,10,'新']);
    const body = state.doc.toString().lastIndexOf('---') + 4;
    const header = state.doc.sliceString(0, body);
    step('remove header', 'replace', [0,body,'']);
    step('restore header', 'replace', [0,0,header]);
    step('replace mounted parser', 'wrapper', 'xml');
    step('higher whole-document parser wins', 'override', true);
    step('remove the higher parser', 'override', false);
    const surrogate = state.doc.toString().indexOf('\ud800');
    step('repair body before enabling strict mode', 'replace', [surrogate,surrogate + 1,'舟']);
    step('strict mounted parser', 'wrapper', 'strict');
    const close = state.doc.toString().lastIndexOf('}');
    let offset;
    assert.throws(() => state.update({changes:{from:close,to:close + 1,insert:']'}}).state, error => {
        offset = Number(/^No parse at (\d+)$/.exec(error.message)?.[1]);
        return error instanceof SyntaxError && Number.isInteger(offset);
    });
    record('rejected body edit', 'reject', [close,close + 1,']',offset]);
    state = initial;
    attachment = 'json';
    record('retained initial', 'retained');
} finally {
    Date.now = now;
    rmSync(scratch, {recursive:true, force:true});
}
