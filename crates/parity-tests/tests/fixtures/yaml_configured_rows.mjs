// node crates/parity-tests/tests/fixtures/yaml_configured_rows.mjs <npm-archive-directory>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'yaml-configured-rows.'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), scratch);
    assert.equal(pins.get('@codemirror/lang-yaml').version, '6.1.3');
    assert.equal(pins.get('@lezer/yaml').version, '1.0.4');
    const {yamlLanguage: stock, yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const {NodeProp} = await load('@lezer/common');
    const {Compartment, EditorState} = await load('@codemirror/state');
    const {Direction, EditorView} = await load('@codemirror/view');
    const {bidiIsolates, defineLanguageFacet, forceParsing, languageDataProp, syntaxTree} =
        await load('@codemirror/language');
    const alternate = defineLanguageFacet({probe: 'alternate default'});
    const isolation = bidiIsolates({alwaysIsolate: true});
    const label = facet => facet === stock.data ? 'stock' : facet === alternate ? 'alternate' : null;
    const properties = type => {
        const direction = type.prop(NodeProp.isolate);
        return [type.id, type.name, direction === undefined ? 'absent' : direction,
            label(type.prop(languageDataProp))];
    };
    const nodes = (root, byteAt) => {
        const seen = [];
        root.cursor().iterate(node => seen.push([...properties(node.type), byteAt(node.from), byteAt(node.to)]));
        return seen;
    };
    const marks = (state, units, byteAt) => {
        const view = {
            state,
            textDirection: Direction.LTR,
            visibleRanges: [{from: 0, to: units}],
            dispatch(spec) { this.state = this.state.update(spec).state; },
            plugin: key => key === isolation[0] ? value : null,
        };
        assert(forceParsing(view, units, 5000));
        const value = isolation[0].create(view);
        const source = view.state.facet(EditorView.bidiIsolatedRanges)[0];
        const rows = [];
        for (let mark = source(view).iter(); mark.value; mark.next()) {
            const {bidiIsolate, attributes} = mark.value.spec;
            assert.equal(bidiIsolate, attributes.dir === 'auto' ? null
                : attributes.dir === 'ltr' ? Direction.LTR : Direction.RTL);
            rows.push([byteAt(mark.from), byteAt(mark.to), attributes.dir]);
        }
        return rows.sort((a, b) => a[0] - b[0] || a[1] - b[1] || a[2].localeCompare(b[2]));
    };

    const body = '名: [plain, "אב 😀"] # note';
    for (const [mode, wrapped, sourceBefore, edits] of [
        ['replace', false, `${body}\r\nlast: trimmed`, [['😀', 'ér']]],
        ['remove', false, body, [[']', ''], ['😀"', '😀"]']]],
        ['replace', true, `---\r\nkey: "前😀" # front\r---\r\n${body}`, [['前😀', 'xyz'], ['😀', 'é'], ['---', '###']]],
        ['remove', true, `---\nkey: "前😀" # front\n---\n${body}`, [['plain', '新']]],
    ]) {
        const configured = stock.configure({props: [
            NodeProp.isolate.add(({name}) => ({FlowSequence: 'ltr', QuotedLiteral: 'rtl', Comment: null})[name]),
        ]}).configure({
            props: [languageDataProp.add(type => type.isTop ? (mode === 'replace' ? alternate : null) : undefined)],
            strict: mode === 'replace',
        }, 'configured YAML');
        assert.equal(configured.data, stock.data);
        const rawParser = configured.parser.configure({bufferLength: 0});
        const extension = wrapped ? yamlFrontmatter({content: configured}) : configured;
        const slot = new Compartment();
        const extensions = [extension, isolation, stock.data.of({probe: 'stock'}),
            slot.of(alternate.of({probe: 'alternate'}))];
        let source = sourceBefore;
        let state = EditorState.create({doc: source, extensions});
        const capture = () => {
            const {units, byteAt} = projectedOffsets(source);
            const tree = syntaxTree(state).topNode;
            const front = tree.getChild('Frontmatter')?.getChild('Stream');
            const attached = wrapped ? tree.lastChild : tree;
            assert.equal(attached.name, 'Stream');
            const groups = new Map();
            let at = 0;
            for (const ch of ['', ...state.doc.toString()]) {
                at += ch.length;
                const probe = JSON.stringify([-1, 1].map(side => [
                    stock.isActiveAt(state, at, side), state.languageDataAt('probe', at, side),
                    state.languageDataAt('commentTokens', at, side).map(tokens => tokens.line),
                ]));
                if (!groups.has(probe)) groups.set(probe, []);
                groups.get(probe).push(byteAt(at));
            }
            assert.equal(at, units);
            return {
                source, data: [...groups].map(([probe, positions]) => [JSON.parse(probe), positions]),
                raw: wrapped ? null : nodes(rawParser.parse(source).topNode, at => {
                    assert(!/^[\uDC00-\uDFFF]/.test(source.slice(at, at + 1)));
                    return Buffer.byteLength(source.slice(0, at));
                }),
                attached: nodes(attached, byteAt),
                front: front ? nodes(front, byteAt) : null,
                regions: stock.findRegions(state).map(({from, to}) => [byteAt(from), byteAt(to)]),
                marks: marks(state, units, byteAt),
            };
        };
        const steps = [capture()];
        for (const [remove, insert] of edits) {
            const from = state.doc.toString().indexOf(remove);
            assert(from >= 0);
            const to = from + remove.length;
            const {byteAt} = projectedOffsets(source);
            const change = [byteAt(from), byteAt(to), insert];
            const tr = state.update({changes: {from, to, insert}});
            source = projectInput(source, tr);
            state = tr.state;
            steps.push({change, ...capture()});
        }
        state = state.update({effects: slot.reconfigure([])}).state;
        steps.push({withoutAlternate: true, ...capture()});
        console.log(JSON.stringify({mode, wrapped, types: configured.parser.nodeSet.types.map(properties), steps}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
