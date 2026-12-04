// Offline audit of raw physical CRLF in configured Lezer mounts.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of SHA-512-pinned archives');
const scratch = mkdtempSync(join(tmpdir(), 'lezer-mounted-oracle.'));
try {
    const {load} = pinnedModules(process.argv[2], scratch);
    const {lezerLanguage} = await load('@codemirror/lang-lezer');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const {EditorState} = await load('@codemirror/state');
    const {forceParsing, syntaxTree} = await load('@codemirror/language');
    const {highlightTree, tags} = await load('@lezer/highlight');
    const configured = lezerLanguage.configure({strict: true}, 'body');
    const cases = [
        ['named', '# 猫😀\r\n\r\n```lezer-conf meta\r\n// 舟😀\r\nR { "a" } // 終\r\n```\r\n',
            markdown({codeLanguages: name => name === 'lezer-conf' ? configured : null})],
        ['fallback', '# 猫😀\r\n\r\n```\r\n// 舟😀\r\nR { "a" } // 終\r\n```\r\n',
            markdown({defaultCodeLanguage: configured})],
        ['quoted', '# 猫😀\r\n\r\n> ```lezer-conf\r\n> // 舟😀\r\n> R { "a" } // 終\r\n> ```\r\n',
            markdown({codeLanguages: name => name === 'lezer-conf' ? configured : null})],
        ['yaml', '---\r\ntitle: 猫😀\r\n---\r\n// 舟😀\r\nR { "a" } // 終\r\n',
            yamlFrontmatter({content: configured})],
    ];
    Date.now = () => 0;
    for (const [mode, source, host] of cases) for (const separator of [null, '\r\n', '\n']) {
        const offsets = raw => separator === '\n' ? {
            units: raw.length,
            byteAt(at) { return Buffer.byteLength(raw.slice(0, at)); },
        } : projectedOffsets(raw);
        const extensions = [host, separator === null ? [] : EditorState.lineSeparator.of(separator)];
        const open = doc => EditorState.create({doc, extensions});
        function measure(state, raw) {
            const {units, byteAt} = offsets(raw);
            assert.equal(state.doc.length, units);
            const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
            assert(forceParsing(view, units, 5000));
            const comments = [];
            highlightTree(syntaxTree(view.state), {style: values => values.includes(tags.lineComment) ? 'comment' : null},
                (from, to) => comments.push([byteAt(from), byteAt(to)]));
            const regions = lezerLanguage.findRegions(view.state).map(({from, to}) => [byteAt(from), byteAt(to)]);
            return {regions, comments};
        }
        const retained = open(source);
        const before = measure(retained, source);
        const pos = source.indexOf('舟');
        const edit = [Buffer.byteLength(source.slice(0, pos)), Buffer.byteLength(source.slice(0, pos + 1)), 'λ字'];
        const edited = source.replace('舟', edit[2]);
        const after = measure(retained.update({changes: {from: offsets(source.slice(0, pos)).units,
            to: offsets(source.slice(0, pos + 1)).units, insert: edit[2]}}).state, edited);
        assert.deepEqual(measure(retained, source), before);
        assert.deepEqual(measure(open(edited), edited), after);
        const from = source.indexOf('"a"') + 2;
        const insert = '\\\r\n' + (mode === 'quoted' ? '> ' : '') + 'b';
        const bad = source.slice(0, from) + insert + source.slice(from);
        function error(probe) {
            try { probe(); return null; }
            catch (err) {
                const pos = /^No parse at (\d+)$/.exec(err.message);
                if (!pos) throw err;
                return offsets(bad).byteAt(Number(pos[1]));
            }
        }
        const errorAt = error(() => measure(open(bad), bad));
        assert.equal(error(() => measure(retained.update({changes: {from: offsets(source.slice(0, from)).units,
            insert}}).state, bad)), errorAt);
        assert.deepEqual(measure(retained, source), before);
        console.log(JSON.stringify({mode, separator, source, before, edit, edited, after,
            strict: {insert, from: Buffer.byteLength(source.slice(0, from)), errorAt}}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
