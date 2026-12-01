// node go_style_tags.mjs <archive-root> > go_style_tags.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'go-style-tags-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {goLanguage} = await load('@codemirror/lang-go');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {EditorState} = await load('@codemirror/state');
    const {bidiIsolates, defineLanguageFacet, languageDataProp, syntaxTree} = await load('@codemirror/language');
    const {NodeProp} = await load('@lezer/common');
    const {Direction, EditorView} = await load('@codemirror/view');
    const {getStyleTags, highlightTree, styleTags, tags} = await load('@lezer/highlight');
    const tagNames = new Map(Object.entries(tags).filter(([, tag]) => typeof tag !== 'function').map(([name, tag]) => [tag, name]));
    for (const [tag, name] of [[tags.definition(tags.variableName), 'variableName:definition'],
        [tags.function(tags.definition(tags.variableName)), 'variableName:definition:function'],
        [tags.definition(tags.typeName), 'typeName:definition'], [tags.function(tags.variableName), 'variableName:function']]) tagNames.set(tag, name);
    const tagName = tag => { assert(tagNames.has(tag), tag.toString()); return tagNames.get(tag); };
    const metadata = defineLanguageFacet({probe: 'configured'});
    const configured = goLanguage.configure({props: [
        languageDataProp.add(row => row.isTop ? metadata : undefined),
        NodeProp.isolate.add(row => ({LineComment: null, String: 'rtl', FunctionDecl: 'auto', DefName: 'ltr'})[row.name]),
        styleTags({
        'FunctionDecl/...': tags.meta,
        'FunctionDecl/DefName': tags.tagName,
        'String!': tags.keyword,
        LineComment: [],
    })]});
    const body = 'package main\r\nimport "fmt"\r\ntype T struct { N int }\r\nfunc hello(x T) {\r\n    // hello\r\n    x.N++; say(`😀名`); fmt.Println(true, nil)\r\n}';
    const mounted = '> ```go-styles\r\n> ' + body.replaceAll('\r\n', '\r\n> ') + '\r\n> ```';
    const isolates = bidiIsolates({alwaysIsolate: true});
    const marks = (state, source) => {
        const {byteAt, units} = projectedOffsets(source);
        const plugin = isolates[0];
        let instance = null;
        const view = {state, textDirection: Direction.LTR, visibleRanges: [{from: 0, to: units}], plugin(key) {
            return key === plugin ? instance : null;
        }};
        instance = plugin.create(view);
        const [lookup] = state.facet(EditorView.bidiIsolatedRanges);
        const ranges = [];
        for (let mark = lookup(view).iter(); mark.value; mark.next()) {
            ranges.push([byteAt(mark.from), byteAt(mark.to), mark.value.spec.attributes.dir]);
        }
        return ranges;
    };
    for (const [mode, source, language] of [['stock', body + '\r\n', goLanguage], ['configured', body + '\r\n', configured],
        ['markdown', mounted, markdown({codeLanguages: name => name === 'go-styles' ? configured : null})]]) {
        const state = EditorState.create({doc: source, extensions: [language, isolates]});
        const from = state.doc.toString().indexOf('😀');
        const tx = state.update({changes: {from, to: from + 2, insert: '木'}});
        const after = projectInput(source, tx);
        const rules = [];
        const rawByte = pos => Buffer.byteLength(source.slice(0, pos));
        if (mode !== 'markdown') language.parser.parse(source).iterate({enter(node) {
            const rule = getStyleTags(node);
            if (rule) rules.push([node.type.id, rawByte(node.from), rawByte(node.to), rule.tags.map(tagName), rule.opaque, rule.inherit]);
        }});
        const spans = (s, raw) => {
            const {byteAt} = projectedOffsets(raw);
            const output = [];
            highlightTree(syntaxTree(s), {style: t => t.map(tagName).join(' ')}, (a, b, label) => {
                const start = byteAt(a), end = byteAt(b), last = output.at(-1);
                if (last && last[1] === start && last[2] === label) last[1] = end;
                else output.push([start, end, label]);
            });
            return output;
        };
        const {byteAt} = projectedOffsets(source);
        const pos = state.doc.toString().indexOf('package') + 2;
        console.log(JSON.stringify({mode, source, after, edit: [byteAt(from), byteAt(from + 2), '木'], rules,
            probeAt: byteAt(pos), data: state.languageDataAt('probe', pos),
            active: goLanguage.isActiveAt(state, pos), pre: spans(state, source), post: spans(tx.state, after),
            marks: mode === 'markdown' ? null : [marks(state, source), marks(tx.state, after)]}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
