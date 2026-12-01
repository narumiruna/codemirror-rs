// Run with Node and a directory of local SHA-512-pinned npm archives.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'yaml-bidi.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {yaml, yamlFrontmatter, yamlLanguage} = await load('@codemirror/lang-yaml');
    const {parser} = await load('@lezer/yaml');
    const {NodeProp} = await load('@lezer/common');
    const {EditorState} = await load('@codemirror/state');
    const {EditorView, Direction} = await load('@codemirror/view');
    const {bidiIsolates, forceParsing} = await load('@codemirror/language');

    const emit = (kind, fields) => console.log(JSON.stringify({kind, ...fields}));
    const types = parser => parser.nodeSet.types.flatMap(type => {
        const direction = type.prop(NodeProp.isolate);
        return direction === undefined ? [] : [[type.id, type.name, direction]];
    });
    const stock = types(yamlLanguage.parser);
    assert.deepEqual(stock, types(parser));
    emit('types', {stock});
    assert.deepEqual(EditorState.create({extensions: yaml()}).facet(EditorView.bidiIsolatedRanges), []);

    const marks = (state, visible, plugin, direction, byteAt) => {
        const view = {
            state,
            textDirection: direction,
            visibleRanges: visible.map(([from, to]) => ({from, to})),
            plugin: key => key === plugin ? value : null,
            dispatch(spec) { this.state = this.state.update(spec).state; },
        };
        assert(forceParsing(view, state.doc.length, 5000));
        const value = plugin.create(view);
        const [source] = view.state.facet(EditorView.bidiIsolatedRanges);
        const decorations = source(view);
        assert.equal(decorations, view.state.facet(EditorView.outerDecorations)[0](view));
        const ranges = [];
        for (let mark = decorations.iter(); mark.value; mark.next()) {
            const {class: name, attributes, inclusive, bidiIsolate} = mark.value.spec;
            assert.deepEqual([name, attributes.dir, inclusive, bidiIsolate], ['cm-iso', 'auto', true, null]);
            ranges.push([byteAt(mark.from), byteAt(mark.to)]);
        }
        return ranges;
    };

    const ascii = 'map: {plain: "quoted", ref: &id !!str text, alias: *id} # note\nblock: |\n  body\n';
    const mixed = '名: [אב, "عرب 😀"] # note\r\nlong_ascii_key: plain\rquoted: "عرب"\nblock: |\r\n  אב';
    const touching = 'x: ["אב 😀","عرب"]';
    const comma = touching.indexOf(',');
    const rawParser = yamlLanguage.parser.configure({bufferLength: 0});
    for (const [name, initial, mode, {fragment, wrapped = false, edits = []} = {}] of [
        ['ascii default', ascii, 'default'],
        ['ascii opted in', ascii, 'always'],
        ['ascii in RTL view', ascii, 'rtl'],
        ['ascii with per-line directions', ascii, 'perLine'],
        ['RTL with mixed line endings', mixed, 'default'],
        ['viewport endpoints touch both quotes', touching, 'always', {fragment: [[comma, comma + 1]]}],
        ['empty viewport', touching, 'always', {fragment: []}],
        ['recover a missing flow closer', '名: ["אב",\r\n  😀 # end', 'always'],
        ['absolute front matter offsets', '---\r\n名: "אב 😀" # note\r---\n[]', 'always', {wrapped: true}],
        ['replace and restore RTL', 'key: "abc 😀"\r\nother: "xyz" # tail', 'default', {
            edits: [['abc', 'אב'], ['אב', 'abc']],
        }],
    ]) {
        const isolation = bidiIsolates({alwaysIsolate: mode === 'always'});
        let state = EditorState.create({doc: initial, extensions: [
            wrapped ? yamlFrontmatter({content: yamlLanguage}) : yaml(), isolation,
            EditorView.perLineTextDirection.of(mode === 'perLine'),
        ]});
        let source = initial;
        const snapshot = () => {
            const {units, byteAt} = projectedOffsets(source);
            const visible = fragment ?? [[0, units]];
            const direction = mode === 'rtl' ? Direction.RTL : Direction.LTR;
            const raw = [];
            const rawByte = at => {
                assert(!/^[\uDC00-\uDFFF]/.test(source.slice(at, at + 1)));
                return Buffer.byteLength(source.slice(0, at));
            };
            if (!wrapped) rawParser.parse(source).iterate({enter(node) {
                if (node.type.prop(NodeProp.isolate)) {
                    raw.push([node.type.id, node.name, rawByte(node.from), rawByte(node.to)]);
                }
            }});
            return {source, visible: visible.map(r => r.map(byteAt)), raw,
                marks: marks(state, visible, isolation[0], direction, byteAt)};
        };
        const steps = [snapshot()];
        for (const [remove, insert] of edits) {
            const from = state.doc.toString().indexOf(remove);
            assert(from >= 0);
            const to = from + remove.length;
            const {byteAt} = projectedOffsets(source);
            const change = [byteAt(from), byteAt(to), insert];
            const tr = state.update({changes: {from, to, insert}});
            state = tr.state;
            source = projectInput(source, tr);
            steps.push({change, ...snapshot()});
        }
        emit('case', {name, mode, wrapped, steps});
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
