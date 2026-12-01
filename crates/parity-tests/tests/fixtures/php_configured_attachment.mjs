// node php_configured_attachment.mjs <archive-root> > php_configured_attachment.jsonl
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'php-configured-attachment-'));
try {
    const {pins, load} = pinnedModules(resolve(process.argv[2]), root);
    const {php, phpLanguage} = await load('@codemirror/lang-php');
    const {html} = await load('@codemirror/lang-html');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {Compartment, EditorState} = await load('@codemirror/state');
    const {EditorView} = await load('@codemirror/view');
    const {syntaxTree} = await load('@codemirror/language');
    const {NodeProp, IterMode} = await load('@lezer/common');
    console.log(JSON.stringify({packages: ['@codemirror/lang-php', '@codemirror/lang-html', '@codemirror/lang-json'].map(key => {
        const {name, version, integrity, commit} = pins.get(key);
        return {name, version, integrity, commit};
    })}));
    const base = html({matchClosingTags: true, selfClosingTags: true, autoCloseTags: true,
        nestedLanguages: [{tag: 'script', attrs: a => a.mode === 'json', parser: jsonLanguage.parser}]});
    const source = '<main>舟\r\n<x-data/>\r\n<?php echo "😀"; ?>\r\n<script mode="json">{"é": 1}</script>\r\n</wrong></main>';
    for (const [mode, doc, ext, needle, insert] of [
        ['stock', source, php(), '"é": 1', '"é": 22'],
        ['bare', source, phpLanguage, '"😀"', '"星"'],
        ['no base', source, php({baseLanguage: null}), '"😀"', '"星"'],
        ['custom base', source, php({baseLanguage: base.language}), 'mode="json"', 'mode="text"'],
        ['plain', '/* 舟😀 */\r\necho $value;', php({plain: true}), '$value', '$x'],
        ['plain with no base', '/* 舟😀 */\r\necho $value;', php({plain: true, baseLanguage: null}), '$value', '$x'],
    ]) {
        const inspect = (state, raw) => {
            const {byteAt} = projectedOffsets(raw);
            const tree = syntaxTree(state), mount = tree.prop(NodeProp.mounted);
            const html = [];
            if (mount) {
                // The HTML tree starts at the first overlay range. Mounted ranges
                // use offsets through template gaps, rather than compact bytes.
                const origin = mount.overlay[0].from;
                mount.tree.iterate({mode: IterMode.IgnoreMounts, enter(node) {
                    const child = node.tree?.prop(NodeProp.mounted);
                    if (child?.parser === jsonLanguage.parser || ['SelfClosingTag', 'MismatchedCloseTag'].includes(node.name)) {
                        html.push([child?.parser === jsonLanguage.parser ? 'custom-json' : node.name,
                            byteAt(origin + node.from), byteAt(origin + node.to)]);
                    }
                }});
            }
            const at = state.doc.toString().indexOf('<main') + 3;
            return {root: tree.type.name, html, overlay: mount?.overlay.map(r => [byteAt(r.from), byteAt(r.to)]) ?? [],
                sources: state.languageDataAt('autocomplete', at).length};
        };
        const slot = new Compartment();
        const state = EditorState.create({doc, extensions: slot.of(ext)});
        const raw = doc.indexOf(needle), from = doc.slice(0, raw).replaceAll('\r\n', '\n').length;
        const edited = doc.slice(0, raw) + insert + doc.slice(raw + needle.length);
        const after = state.update({changes: {from, to: from + needle.length, insert}}).state;
        const at = Buffer.byteLength(doc.slice(0, raw));
        const entry = EditorState.create({doc: '<section', selection: {anchor: 8}, extensions: ext});
        const view = {state: entry, composing: false, dispatch(transactions) { this.state = transactions.at(-1).state; }};
        const proposal = () => entry.update({changes: {from: 8, insert: '>'}, selection: {anchor: 9}});
        if (!entry.facet(EditorView.inputHandler).some(handler => handler(view, 8, 8, '>', proposal))) {
            view.state = proposal().state;
        }
        console.log(JSON.stringify({mode, doc, edit: [at, at + Buffer.byteLength(needle), insert], edited,
            before: inspect(state, doc), after: inspect(after, edited), input: view.state.doc.toString()}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
