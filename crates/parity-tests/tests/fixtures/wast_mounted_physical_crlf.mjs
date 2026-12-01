// Replay mounted WAST comment highlights and source regions using pinned archives.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';
import {projectedOffsets} from './editor_line_offsets.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of pinned archives');
const root = mkdtempSync(join(tmpdir(), 'wast-mounted-physical-crlf.'));
try {
    const {load} = pinnedModules(process.argv[2], root);
    const {wast, wastLanguage} = await load('@codemirror/lang-wast');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const {EditorState} = await load('@codemirror/state');
    const {LanguageDescription, forceParsing, syntaxTree} = await load('@codemirror/language');
    const {highlightTree, tags} = await load('@lezer/highlight');
    const cases = [
        ['Markdown', '猫\r\n\r\n```wast\r\n(module ;; 舟😀\r\n  (func)\r\n) ;; tail\r\n```\r\n'],
        ['Markdown quote', '猫\r\n\r\n> ```wast\r\n> (module ;; 舟😀\r\n>   (func)\r\n> ) ;; tail\r\n> ```\r\n'],
        ['front matter', '---\r\nname: 猫\r\n---\r\n(module ;; 舟😀\r\n  (func)\r\n) ;; tail\r\n'],
    ];
    for (const [where, source] of cases) for (const separator of [null, '\n', '\r\n']) {
        const lang = where === 'front matter' ? yamlFrontmatter({content: wast()})
            : markdown({codeLanguages: [LanguageDescription.of({name: 'WAST', support: wast()})]});
        const extensions = [lang, separator === null ? [] : EditorState.lineSeparator.of(separator)];
        const offsets = raw => separator === '\n' ? {
            units: raw.length,
            byteAt(unit) { return Buffer.byteLength(raw.slice(0, unit)); },
        } : projectedOffsets(raw);
        function measure(state, raw) {
            const {units, byteAt} = offsets(raw);
            assert.equal(state.doc.length, units);
            const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
            assert(forceParsing(view, units, 5_000));
            const comments = [];
            highlightTree(syntaxTree(view.state), {style: values => values.includes(tags.lineComment) ? 'comment' : null},
                (from, to) => comments.push([byteAt(from), byteAt(to)]));
            const regions = wastLanguage.findRegions(view.state).map(({from, to}) => [byteAt(from), byteAt(to)]);
            return {comments, regions};
        }
        const state = EditorState.create({doc: source, extensions});
        const at = source.indexOf('舟'), from = Buffer.byteLength(source.slice(0, at));
        const unit = offsets(source.slice(0, at)).units;
        const edit = [from, from + Buffer.byteLength('舟'), 'λ字'];
        const next = state.update({changes: {from: unit, to: unit + 1, insert: edit[2]}}).state;
        const edited = source.replace('舟', edit[2]);
        console.log(JSON.stringify({where, source, separator, edit, edited,
            before: measure(state, source), after: measure(next, edited)}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
