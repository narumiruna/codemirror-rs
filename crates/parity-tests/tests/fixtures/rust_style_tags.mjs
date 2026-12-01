// node rust_style_tags.mjs <archive-root> > rust_style_tags.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(realpathSync(tmpdir()), 'codemirror-rust-styles.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {rustLanguage} = await load('@codemirror/lang-rust');
    const {EditorState} = await load('@codemirror/state');
    const {syntaxTree} = await load('@codemirror/language');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {getStyleTags, highlightTree, styleTags, tags} = await load('@lezer/highlight');
    const styles = new Map(Object.entries(tags).filter(([, tag]) => typeof tag !== 'function').map(([name, tag]) => [tag, name]));
    for (const [tag, name] of [[tags.special(tags.string), 'string:special'],
        [tags.special(tags.variableName), 'variableName:special'], [tags.definition(tags.variableName), 'variableName:definition'],
        [tags.function(tags.variableName), 'variableName:function'], [tags.function(tags.propertyName), 'propertyName:function'],
        [tags.function(tags.definition(tags.variableName)), 'variableName:definition:function']]) styles.set(tag, name);
    const name = tag => { assert(styles.has(tag), tag.toString()); return styles.get(tag); };
    const summarize = (tree, byteAt) => {
        const rules = [], colors = [];
        tree.iterate({enter(node) {
            const style = getStyleTags(node);
            if (style) rules.push([node.type.id, byteAt(node.from), byteAt(node.to), style.tags.map(name), style.opaque, style.inherit]);
        }});
        highlightTree(tree, {style: input => input.map(name).join(' ')}, (from, to, color) => {
            const start = byteAt(from), end = byteAt(to), last = colors.at(-1);
            if (last && last[1] === start && last[2] === color) last[1] = end;
            else colors.push([start, end, color]);
        });
        return {rules, colors};
    };
    const configured = rustLanguage.configure({props: [styleTags({
        'Attribute/...': tags.comment,
        'FunctionItem/BoundIdentifier': tags.tagName,
        'CallExpression/FieldExpression/FieldIdentifier': tags.propertyName,
        'RawString!': tags.keyword,
        LineComment: [],
    })]});
    const source = '#[cfg(test)]\r\nuse crate::foo;\r\nfn call<\'a>(x: &\'a Foo) {\r\n  // comment\r\n  let s = r#"😀舟"#;\r\n  x.name(); f(3.14, true, s);\r\n  crate::log!(s);\r\n}\r\n';
    for (const [mode, raw, lang] of [['stock', source, rustLanguage], ['configured', source, configured],
        ['markdown', '舟\r\n\r\n```rust-config\r\n' + source + '```', markdown({codeLanguages: info => info === 'rust-config' ? configured : null})]]) {
        const state = EditorState.create({doc: raw, extensions: [lang]});
        const at = state.doc.toString().indexOf('😀');
        const tx = state.update({changes: {from: at, to: at + 2, insert: '新'}});
        const after = projectInput(raw, tx);
        const {byteAt} = projectedOffsets(raw);
        const describe = (current, text) => summarize(syntaxTree(current), projectedOffsets(text).byteAt).colors;
        const rawTree = mode === 'markdown' ? null : summarize(lang.parser.parse(raw), pos => Buffer.byteLength(raw.slice(0, pos)));
        console.log(JSON.stringify({mode, source: raw, raw: rawTree, edit: [byteAt(at), byteAt(at + 2), '新'], after,
            pre: describe(state, raw), post: describe(tx.state, after)}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
