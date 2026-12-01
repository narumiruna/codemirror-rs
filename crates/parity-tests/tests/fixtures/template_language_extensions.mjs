// node template_language_extensions.mjs <archive-root> > template_language_extensions.jsonl
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';
import {projectedOffsets} from './editor_line_offsets.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'template-language-extensions-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {angular, angularLanguage} = await load('@codemirror/lang-angular');
    const {vue, vueLanguage} = await load('@codemirror/lang-vue');
    const {html} = await load('@codemirror/lang-html');
    const {EditorState} = await load('@codemirror/state');
    const {EditorView} = await load('@codemirror/view');
    const {syntaxTree} = await load('@codemirror/language');
    for (const [mode, extension, attribute] of [
        ['angular-language', angularLanguage, '[title]'],
        ['angular-support', angular(), '[title]'],
        ['angular-base', angular({base: html({matchClosingTags: false, selfClosingTags: true})}), '[title]'],
        ['angular-plain-base', angular({base: html()}), '[title]'],
        ['vue-language', vueLanguage, ':title'],
        ['vue-support', vue(), ':title'],
        ['vue-base', vue({base: html({matchClosingTags: false})}), ':title'],
    ]) {
        const doc = `舟\r\n<widget/>\r\n<span ${attribute}="name">hello</span>`;
        const state = EditorState.create({doc, extensions: extension});
        const from = state.doc.toString().lastIndexOf('span');
        const mapped = projectedOffsets(doc).byteAt(from);
        const edited = doc.slice(0, doc.lastIndexOf('span')) + 'div>';
        function inspect(state, raw) {
            const {byteAt} = projectedOffsets(raw);
            const tree = syntaxTree(state), nodes = [];
            tree.iterate({enter(node) {
                if (['SelfClosingTag', 'CloseTag', 'MismatchedCloseTag', 'SingleExpression'].includes(node.name))
                    nodes.push([node.name, byteAt(node.from), byteAt(node.to)]);
            }});
            const scope = at => ({sources: state.languageDataAt('autocomplete', at, 1).length,
                brackets: state.languageDataAt('closeBrackets', at, 1).map(value => value.brackets ?? null)});
            return {nodes, host: scope(0), mounted: scope(state.doc.toString().indexOf('name') + 1)};
        }
        const before = inspect(state, doc);
        const after = inspect(state.update({changes: {from, to: from + 4, insert: 'div'}}).state, edited);
        // Use the actual installed input handlers, without a DOM or IME.
        const entry = EditorState.create({doc: '<span', selection: {anchor: 5}, extensions: extension});
        const view = {state: entry, composing: false, dispatch(trs) { this.state = trs.at(-1).state; }};
        const proposal = () => entry.update({changes: {from: 5, insert: '>'}, selection: {anchor: 6}});
        if (!entry.facet(EditorView.inputHandler).some(handler => handler(view, 5, 5, '>', proposal))) {
            view.state = proposal().state;
        }
        console.log(JSON.stringify({mode, doc, edit: [mapped, mapped + 4, 'div'], edited, before, after,
            input: [view.state.doc.toString(), view.state.selection.main.head]}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
