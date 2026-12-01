// node yaml_style_tags.mjs <archive-root> > yaml_style_tags.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(realpathSync(tmpdir()), 'codemirror-yaml-styles.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {yamlLanguage, yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const {EditorState} = await load('@codemirror/state');
    const {syntaxTree} = await load('@codemirror/language');
    const {NodeProp} = await load('@lezer/common');
    const {getStyleTags, highlightTree, styleTags, tags} = await load('@lezer/highlight');
    const tagNames = new Map(Object.entries(tags).filter(([, tag]) => typeof tag !== 'function').map(([name, tag]) => [tag, name]));
    tagNames.set(tags.special(tags.string), 'string.special');
    tagNames.set(tags.definition(tags.propertyName), 'propertyName.definition');
    const style = names => names.map(tag => {
        assert(tagNames.has(tag), `unknown style tag ${tag}`);
        return tagNames.get(tag);
    });
    const colors = (tree, byteAt) => {
        const spans = [];
        highlightTree(tree, {style: tags => style(tags).join(' ')}, (from, to, css) => {
            const a = byteAt(from), b = byteAt(to), last = spans.at(-1);
            if (last?.[1] === a && last[2] === css) last[1] = b;
            else spans.push([a, b, css]);
        });
        return spans;
    };
    const rawRules = (tree, byteAt) => {
        const rules = [];
        tree.iterate({enter(node) {
            const rule = getStyleTags(node);
            if (rule) rules.push([node.type.id, byteAt(node.from), byteAt(node.to), style(rule.tags), rule.inherit, rule.opaque]);
        }});
        return rules;
    };
    const source = 'name: "אב😀" # comment\r\nitems: [one, two]\r\ndetail: {inner: &x 外}\r\ncopy: *x\r\n';
    const props = [styleTags({
        'BlockMapping/...': tags.emphasis,
        'FlowSequence!': tags.string,
        'Key/Literal': tags.keyword,
        Comment: [],
    })];
    const configured = yamlLanguage.configure({props}, 'styled-yaml');
    const rows = yamlLanguage.parser.nodeSet.types.filter(type => type.prop(NodeProp.openedBy) || type.prop(NodeProp.closedBy));
    console.log(JSON.stringify({type: 'rows', rows: rows.map(type => [type.id, type.name, type.prop(NodeProp.openedBy) ?? null, type.prop(NodeProp.closedBy) ?? null])}));
    for (const [mode, language, raw] of [
        ['stock', yamlLanguage, source],
        ['configured', configured, source],
        ['wrapper', yamlFrontmatter({content: configured}), '---\r\npreamble: 外\r\n---\r\n' + source],
    ]) {
        const initial = EditorState.create({doc: raw, extensions: [language]});
        const from = initial.doc.toString().indexOf('😀');
        const insert = '鳥é';
        const tx = initial.update({changes: {from, to: from + 2, insert}});
        const after = projectInput(raw, tx);
        const output = (s, original) => colors(syntaxTree(s), projectedOffsets(original).byteAt);
        const rules = mode === 'wrapper' ? null : rawRules(language.parser.parse(raw), pos => Buffer.byteLength(raw.slice(0, pos)));
        console.log(JSON.stringify({mode, source: raw, after, edit: [projectedOffsets(raw).byteAt(from), projectedOffsets(raw).byteAt(from + 2), insert],
            rules, beforeStyles: output(initial, raw), afterStyles: output(tx.state, after)}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
