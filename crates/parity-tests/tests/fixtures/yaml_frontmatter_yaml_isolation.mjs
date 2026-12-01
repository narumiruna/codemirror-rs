// node crates/parity-tests/tests/fixtures/yaml_frontmatter_yaml_isolation.mjs <npm-archive-directory>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const local = mkdtempSync(join(tmpdir(), 'yaml-frontmatter-yaml-isolation.'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), local);
    assert.equal(pins.get('@codemirror/lang-yaml').version, '6.1.3');
    assert.equal(pins.get('@lezer/yaml').version, '1.0.4');
    const {yamlLanguage, yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const {EditorState} = await load('@codemirror/state');
    const {bidiIsolates, forceParsing} = await load('@codemirror/language');
    const {Direction, EditorView} = await load('@codemirror/view');
    const {NodeProp} = await load('@lezer/common');
    const configuredYaml = yamlLanguage.configure({props: [NodeProp.isolate.add(({name}) => ({
        FlowSequence: 'ltr', QuotedLiteral: 'rtl', Comment: null,
    })[name])]});
    const header = '---\r\nname: "אב 😀" # header\r---\r\n';
    for (const {name, initial, configured = false, always = false, fragments, edits = []} of [
        {name: 'stock YAML in both mounts on RTL lines',
            initial: header + 'items: ["عرب", tail] # body\rlong_english_key: text',
            edits: [['text', 'ערך'], [header, '']]},
        {name: 'configured YAML body and stock header in a split viewport', configured: true,
            always: true, fragments: ['אב', 'value', 'body'],
            initial: header + 'items: ["value", tail] # body\nother: "hidden"',
            edits: [['😀', '猫😀'], ['value', 'value😀']]},
        {name: 'configured YAML without a header on a lone CR line', configured: true,
            initial: 'long_english_key: text\rquoted: "אב" # body'},
    ]) {
        let source = initial;
        const isolation = bidiIsolates({alwaysIsolate: always});
        const [plugin] = isolation;
        let state = EditorState.create({doc: source, extensions: [
            yamlFrontmatter({content: configured ? configuredYaml : yamlLanguage}), isolation,
        ]});
        function capture() {
            const {units, byteAt} = projectedOffsets(source);
            const visible = fragments?.map(part => {
                const from = state.doc.toString().indexOf(part);
                assert(from >= 0, part);
                return {from, to: from + part.length};
            }) ?? [{from: 0, to: units}];
            const view = {state, visibleRanges: visible, textDirection: Direction.LTR,
                dispatch(spec) { this.state = this.state.update(spec).state; },
                plugin: key => key === plugin ? value : null};
            assert(forceParsing(view, units, 5000));
            const value = plugin.create(view);
            const [ranges] = view.state.facet(EditorView.bidiIsolatedRanges);
            const marks = [];
            for (let mark = ranges(view).iter(); mark.value; mark.next()) {
                const {class: name, inclusive, attributes, bidiIsolate} = mark.value.spec;
                const direction = {auto: null, ltr: Direction.LTR, rtl: Direction.RTL}[attributes.dir];
                assert.deepEqual([name, inclusive, bidiIsolate], ['cm-iso', true, direction]);
                marks.push([byteAt(mark.from), byteAt(mark.to), attributes.dir]);
            }
            return {source, visible: visible.map(({from, to}) => [byteAt(from), byteAt(to)]), marks};
        }
        const steps = [capture()];
        for (const [remove, insert] of edits) {
            const from = state.doc.toString().indexOf(remove.replace(/\r\n?/g, '\n'));
            assert(from >= 0);
            const to = from + remove.replace(/\r\n?/g, '\n').length;
            const {byteAt} = projectedOffsets(source);
            const change = [byteAt(from), byteAt(to), insert];
            const tr = state.update({changes: {from, to, insert}});
            source = projectInput(source, tr);
            state = tr.state;
            steps.push({change, ...capture()});
        }
        console.log(JSON.stringify({name, configured, always, steps}));
    }
} finally {
    rmSync(local, {recursive: true, force: true});
}
