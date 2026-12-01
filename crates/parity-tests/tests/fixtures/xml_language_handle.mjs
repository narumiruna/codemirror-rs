// node xml_language_handle.mjs <archive-root> > xml_language_handle.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(realpathSync(tmpdir()), 'codemirror-xml-language.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {xmlLanguage} = await load('@codemirror/lang-xml');
    const {Compartment, EditorState} = await load('@codemirror/state');
    const {defineLanguageFacet, languageDataProp, syntaxTree} = await load('@codemirror/language');
    const {NodeProp} = await load('@lezer/common');
    const {getStyleTags, highlightTree, styleTags, tags} = await load('@lezer/highlight');
    const row = type => [type.id, type.name, type.isTop, type.isError, type.isSkipped, type.isAnonymous,
        type.prop(NodeProp.closedBy) ?? null, type.prop(NodeProp.openedBy) ?? null, type.prop(NodeProp.isolate) ?? null];
    const emit = data => console.log(JSON.stringify(data));
    emit({kind: 'rows', types: xmlLanguage.parser.nodeSet.types.map(row)});

    const source = '<root a="אב&amp;😀">\r\n<!-- note --> <名/>\r\n</root>';
    const alternate = defineLanguageFacet({probe: 'alternate default'});
    const styled = xmlLanguage.configure({props: [
        NodeProp.isolate.add(type => ({OpenTag: null, AttributeValue: 'rtl', Comment: 'ltr'})[type.name]),
        styleTags({TagName: tags.keyword, 'AttributeValue!': tags.string, Comment: []}),
    ]}, 'configured-xml');
    const marker = new NodeProp();
    const choose = (mode) => {
        if (mode === 'stock') return xmlLanguage;
        if (mode === 'styled') return styled;
        return styled.configure({props: [
            languageDataProp.add(type => type.isTop ? (mode === 'replaced' ? alternate : null) : undefined),
            marker.add(type => type.isTop ? mode : undefined),
        ]});
    };
    const labels = new Map(Object.entries(tags).filter(([, tag]) => typeof tag !== 'function')
        .map(([name, tag]) => [tag, name]));
    labels.set(tags.special(tags.string), 'string.special');
    const describe = (tree, byte) => {
        const nodes = [], colors = [], rules = [];
        tree.iterate({enter(node) {
            const from = byte(node.from), to = byte(node.to);
            nodes.push([node.type.id, from, to, node.type.prop(NodeProp.isolate) ?? null, node.type.prop(marker) ?? null]);
            const rule = getStyleTags(node);
            if (rule) rules.push([node.type.id, from, to, rule.tags.map(tag => labels.get(tag)), rule.opaque, rule.inherit]);
        }});
        highlightTree(tree, {style: styles => styles.map(tag => {
            assert(labels.has(tag), `${tag}`);
            return labels.get(tag);
        }).join(' ')}, (from, to, css) => {
            const start = byte(from), end = byte(to), last = colors.at(-1);
            if (last && last[1] === start && last[2] === css) last[1] = end;
            else colors.push([start, end, css]);
        });
        return {nodes, colors, rules};
    };
    for (const mode of ['stock', 'styled', 'replaced', 'removed']) {
        const lang = choose(mode);
        const slot = new Compartment();
        const state = EditorState.create({doc: source, extensions: [lang, xmlLanguage.data.of({probe: 'stock'}),
            slot.of(alternate.of({probe: 'alternate'}))]});
        const current = (state, raw) => {
            const byte = projectedOffsets(raw).byteAt;
            const {nodes, colors} = describe(syntaxTree(state), byte);
            return {name: lang.name, data: state.languageDataAt('probe', 1),
                active: xmlLanguage.isActiveAt(state, 1), regions: xmlLanguage.findRegions(state).map(r => [byte(r.from), byte(r.to)]),
                nodes, colors};
        };
        const {nodes, rules} = describe(lang.parser.parse(source), pos => Buffer.byteLength(source.slice(0, pos)));
        const raw = {nodes, rules};
        const from = state.doc.toString().indexOf('😀');
        const edit = state.update({changes: {from, to: from + 2, insert: '𐀀é'}});
        const sourceAfter = projectInput(source, edit);
        const before = current(state, source), after = current(edit.state, sourceAfter);
        const withoutData = state.update({effects: slot.reconfigure([])}).state;
        assert.equal(syntaxTree(withoutData), syntaxTree(state));
        emit({kind: 'configured', mode, source, raw, before, after, sourceAfter,
            withoutData: withoutData.languageDataAt('probe', 1)});
    }
    const treeRows = (tree, byte) => {
        const nodes = [];
        tree.iterate({enter(n) { nodes.push([n.type.id, byte(n.from), byte(n.to)]); }});
        return nodes;
    };
    for (const source of ['<a <<a/>', '<a <<b/>', '<a   <<a/>', '<名\r\n<<魚/>', '<r><a <<b/></r>', '<a <<😀/>']) {
        const state = EditorState.create({doc: source, extensions: [xmlLanguage]});
        const {byteAt} = projectedOffsets(source);
        const at = state.doc.toString().indexOf('<<');
        const tx = state.update({changes: {from: at, to: at + 1, insert: '>'}});
        const repaired = projectInput(source, tx);
        emit({kind: 'adjacent', source, at: byteAt(at), repaired,
            raw: treeRows(xmlLanguage.parser.parse(source), pos => Buffer.byteLength(source.slice(0, pos))),
            before: treeRows(syntaxTree(state), byteAt),
            after: treeRows(syntaxTree(tx.state), projectedOffsets(repaired).byteAt)});
    }
    const strict = xmlLanguage.configure({strict: true}, 'strict-xml');
    for (const source of ['<a/>', '<a attr="😀"/>\r\n', '<a attr=>', '<a attr="broken', '<a></b>']) {
        let ok = true;
        try { strict.parser.parse(source); } catch (error) {
            assert(error instanceof SyntaxError, String(error));
            ok = false;
        }
        emit({kind: 'strict', source, ok});
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
