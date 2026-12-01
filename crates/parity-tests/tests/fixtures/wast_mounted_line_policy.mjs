// Replay WAST comments and indentation under the host's line policy.
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';
import {projectedOffsets} from './editor_line_offsets.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'cm-wast-mount-lines.'));
try {
    const {load} = pinnedModules(process.argv[2], scratch);
    const {EditorState, Text} = await load('@codemirror/state');
    const {LanguageDescription, foldable, getIndentation, syntaxTree} = await load('@codemirror/language');
    const {wast, wastLanguage} = await load('@codemirror/lang-wast');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const cases = [];
    for (const where of ['Markdown', 'front matter']) {
        for (const [label, eol, separator] of [['default', '\r\n', null], ['explicit CRLF', '\r\n', '\r\n'], ['explicit LF', '\n', '\n']]) {
            const body = `(module ;; 💡\r i32.const 0${eol}  (func${eol}    (i32.const 9)${eol}  )${eol})`;
            const prefix = where === 'Markdown' ? `猫${eol}${eol}\`\`\`wast${eol}` : `---${eol}name: 猫${eol}---${eol}`;
            const suffix = where === 'Markdown' ? `${eol}\`\`\`${eol}` : eol;
            cases.push([`${where}: ${label}`, where, prefix+body+suffix, separator]);
        }
    }
    for (const [name, where, source, separator] of cases) {
        const lang = where === 'Markdown' ? markdown({codeLanguages: [LanguageDescription.of({name: 'WAST', support: wast()})]})
            : yamlFrontmatter({content:wast()});
        const doc = separator === null ? source : Text.of(source.split(/\r?\n/));
        const state = EditorState.create({doc, extensions: [lang, separator === null ? [] : EditorState.lineSeparator.of(separator)]});
        function measure(raw,state) {
            const {byteAt} = projectedOffsets(raw);
            const editor = state.doc.toString();
            const tree = syntaxTree(state);
            const positions = ['i32.const', '(func', '9)'].map(needle => {
                const at = editor.indexOf(needle);
                return [byteAt(at), tree.resolveInner(at,1).name, getIndentation(state,at)];
            });
            const line = state.doc.lineAt(editor.indexOf('(func'));
            const range = foldable(state,line.from,line.to);
            const folds = [byteAt(line.from),byteAt(line.to),range ? [byteAt(range.from),byteAt(range.to)] : null];
            const regions = wastLanguage.findRegions(state).map(({from,to}) => [byteAt(from),byteAt(to)]);
            return {source:raw, positions, folds, regions};
        }
        const before = measure(source,state);
        const at = source.indexOf('const 0') + 'const '.length;
        const [unit,edit] = [projectedOffsets(source.slice(0,at)).units,Buffer.byteLength(source.slice(0,at))];
        const updated = state.update({changes:{from:unit,to:unit+1,insert:'17'}}).state;
        const after = measure(source.slice(0,at) + '17' + source.slice(at+1), updated);
        console.log(JSON.stringify({name,where,separator,edit,before,after}));
    }
} finally {
    rmSync(scratch,{recursive:true,force:true});
}
