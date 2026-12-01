// Replay the newline command's bracket checks with configured JSON rows.
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';
import {projectedOffsets} from './editor_line_offsets.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'cm-json-enter-roles.'));
try {
    const {load} = pinnedModules(process.argv[2], scratch);
    const {EditorState} = await load('@codemirror/state');
    const {insertNewlineAndIndent} = await load('@codemirror/commands');
    const {LanguageSupport, LanguageDescription} = await load('@codemirror/language');
    const {NodeProp} = await load('@lezer/common');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const cases = [
        ['stock spaced array', 'stock', '[  ¦  ]'],
        ['stock string content', 'stock', '{"名": "[  ¦  ]"}'],
        ['empty closer list', 'empty', '[  ¦  ]'],
        ['plain adjacent pair still splits', 'empty', '[¦]'],
        ['custom property closer', 'property', '{ ¦ "猫": 2 }'],
        ['custom multi-byte string closer', 'string', '[  ¦  "💡"]'],
        ['role must match next child', 'property', '{  ¦  }'],
        ['no split across existing line breaks', 'string', '[\n   ¦ "💡"]'],
    ];
    for (const context of ['root', 'Markdown', 'quoted Markdown', 'front matter']) {
        for (const [name, config, marked] of cases) {
            const roles = config === 'empty' ? {'[': []} : config === 'property' ? {'{': ['Property']}
                : config === 'string' ? {'[': ['String']} : null;
            const language = roles ? jsonLanguage.configure({props: [NodeProp.closedBy.add(roles)]}) : jsonLanguage;
            const json = new LanguageSupport(language);
            let body = marked;
            let extension = json.extension;
            if (context === 'Markdown' || context === 'quoted Markdown') {
                body = '```json\n' + body + '\n```\n';
                if (context === 'quoted Markdown') body = body.replace(/^(?=.)/gm, '> ');
                body = '猫\n\n' + body;
                extension = markdown({codeLanguages: [LanguageDescription.of({name: 'JSON', support: json})]}).extension;
            } else if (context === 'front matter') {
                body = '---\nname: 猫\n---\n' + body;
                extension = yamlFrontmatter({content: json}).extension;
            }
            const at = body.indexOf('¦');
            const source = body.replace('¦', '');
            const state = EditorState.create({doc: source, selection: {anchor: at}, extensions: extension});
            let next;
            if (!insertNewlineAndIndent({state, dispatch: tr => { next = tr.state; }})) throw Error('Enter not handled');
            const output = next.doc.toString();
            console.log(JSON.stringify({name, context, config, source, output, head: projectedOffsets(source).byteAt(at),
                after: projectedOffsets(output).byteAt(next.selection.main.head)}));
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
