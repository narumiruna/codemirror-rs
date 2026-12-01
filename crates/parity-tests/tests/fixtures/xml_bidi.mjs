// node crates/parity-tests/tests/fixtures/xml_bidi.mjs [pinned-archive-directory]
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const allKinds = '<?pi?>\r\n<!DOCTYPE r>\r<r x="אב&amp;😀">plain <![CDATA[אב]]>\r\n<!--عرب\r more-->\r\n<n y=\'ok\'/></bad></r>';
const ascii = '<r a="one">plain<!--note--><s/></r>';
const mixed = '<root>\r\n  <א a="😀">txt\r  </א>\r\n  <latin x="z"/>\r</root>';
const cases = [
    ['not installed', allKinds, {enabled: false}],
    ['all six node kinds plus unmarked neighbors', allKinds, {always: true}],
    ['mixed lines use the RTL optimization', allKinds, {}],
    ['an isolate in a nine-unit gap', '<r>א\r\n<!---->\r\nב</r>', {}],
    ['an isolate in a ten-unit gap', '<r>א\r\n<!--x-->\r\nב</r>', {}],
    ['ASCII optimization', ascii, {}],
    ['unconditional ASCII marks', ascii, {always: true}],
    ['RTL view', ascii, {rtl: true}],
    ['direction can vary by line', ascii, {perLine: true}],
    ['lone CR separates RTL and ASCII lines', mixed, {}],
    ['one fragment inside the nested value', allKinds, {parts: ['😀'], always: true}],
    ['two disjoint subranges return full tags', ascii, {parts: ['ne', 's/'], always: true}],
    ['viewport endpoints touch separate isolates', ascii, {parts: ['plain'], always: true}],
    ['viewport outside all isolates', allKinds, {parts: ['DOCTYPE'], always: true}],
    ['unclosed comment', '<r>\r\n<!--אב😀', {}],
    ['unclosed attribute value', '<r a="אב😀', {always: true}],
    ['snapshot before edit', mixed, {always: true}],
    ['edit moves later marks', mixed, {always: true, edit: ['😀', '𐀀&new;']}],
];

const scratch = mkdtempSync(join(realpathSync(tmpdir()), 'xml-bidi.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2] ?? join(scratch, 'archives')), scratch);
    const {xml, xmlLanguage} = await load('@codemirror/lang-xml');
    const {bidiIsolates, forceParsing, syntaxTree} = await load('@codemirror/language');
    const {EditorState} = await load('@codemirror/state');
    const {Direction, EditorView} = await load('@codemirror/view');
    const {NodeProp} = await load('@lezer/common');
    assert.deepEqual(xmlLanguage.parser.nodeSet.types.filter(type => type.prop(NodeProp.isolate))
        .map(type => [type.name, type.prop(NodeProp.isolate)]), [
        ['OpenTag', 'auto'], ['AttributeValue', 'auto'], ['CloseTag', 'auto'],
        ['SelfClosingTag', 'auto'], ['Comment', 'auto'], ['MismatchedCloseTag', 'auto'],
    ]);
    for (const [name, input, {enabled = true, always = false, rtl = false, perLine = false,
        parts, edit}] of cases) {
        const isolation = enabled ? bidiIsolates({alwaysIsolate: always}) : [];
        const [plugin] = isolation;
        let source = input;
        let state = EditorState.create({doc: input, extensions: [xml(), isolation,
            EditorView.perLineTextDirection.of(perLine)]});
        let change = null;
        if (edit) {
            const [old, insert] = edit, from = state.sliceDoc().indexOf(old), to = from + old.length;
            assert(from >= 0);
            const {byteAt} = projectedOffsets(source);
            change = [byteAt(from), byteAt(to), insert];
            const transaction = state.update({changes: {from, to, insert}});
            source = projectInput(source, transaction);
            state = transaction.state;
        }
        const {units, byteAt} = projectedOffsets(source);
        const visible = parts ? parts.map(part => {
            const at = state.sliceDoc().indexOf(part);
            assert(at >= 0);
            return {from: at, to: at + part.length};
        }) : [{from: 0, to: units}];
        let value;
        const view = {
            state,
            visibleRanges: visible,
            textDirection: rtl ? Direction.RTL : Direction.LTR,
            plugin: key => key === plugin ? value : null,
            dispatch(spec) { this.state = this.state.update(spec).state; },
        };
        assert(forceParsing(view, units, 5000), name);
        const annotated = [], marks = [];
        syntaxTree(view.state).iterate({enter(node) {
            const dir = node.type.prop(NodeProp.isolate);
            if (dir) annotated.push([node.name, byteAt(node.from), byteAt(node.to), dir]);
        }});
        if (plugin) {
            value = plugin.create(view);
            const decorations = view.state.facet(EditorView.bidiIsolatedRanges)[0](view);
            assert.equal(view.state.facet(EditorView.outerDecorations)[0](view), decorations);
            for (let mark = decorations.iter(); mark.value; mark.next()) {
                const {class: cssClass, attributes, inclusive, bidiIsolate} = mark.value.spec;
                assert.equal(cssClass, 'cm-iso');
                assert.equal(inclusive, true);
                assert.equal(bidiIsolate, null);
                marks.push([byteAt(mark.from), byteAt(mark.to), attributes.dir]);
            }
        } else {
            assert.deepEqual(view.state.facet(EditorView.bidiIsolatedRanges), []);
        }
        console.log(JSON.stringify({name, input, source, enabled, always, rtl, perLine, change,
            visible: visible.map(({from, to}) => [byteAt(from), byteAt(to)]), annotated, marks}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
