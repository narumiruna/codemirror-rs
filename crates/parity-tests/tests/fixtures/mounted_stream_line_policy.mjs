// Replay with Node and the directory of SHA-512-pinned npm archives.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'mounted-stream-lines.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {languages} = await load('@codemirror/language-data');
    const {forceParsing, syntaxTree} = await load('@codemirror/language');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const {EditorState, Text} = await load('@codemirror/state');
    const {highlightTree, tags} = await load('@lezer/highlight');
    for (const [name, info, body, watched] of [
        ['diff', 'diff', '+猫\r-🦀\r\n+end\n', ['inserted', 'deleted']],
        ['C#', 'csharp', '// 猫\rpublic class Child { }\r\n// 🦀\n', ['lineComment', 'keyword']],
    ]) {
        const description = languages.find(entry => entry.name === name);
        assert(description, name);
        const support = await description.load();
        for (const [wrapper, prefix, suffix, extension] of [
            ['markdown', '# 説明 😀\r\n\r\n```' + info + '\n', '```\r\n', markdown({codeLanguages: [description]})],
            ['frontmatter', '---\r\ntitle: 説明 😀\n---\r\n', '', yamlFrontmatter({content: support})],
        ]) {
            let source = prefix + body + suffix;
            const start = Buffer.byteLength(prefix);
            const end = Buffer.byteLength(prefix + body);
            const initial = source;
            const highlighter = {style: styles => watched.find(name => styles.includes(tags[name])) ?? null};
            const snapshots = new Map();
            for (const separator of [null, '\n', '||']) {
                source = initial;
                const doc = separator === null ? source : Text.of(source.split(/\r?\n/));
                const view = {state: EditorState.create({doc, extensions: [
                    extension, separator === null ? [] : EditorState.lineSeparator.of(separator),
                ]}), dispatch(spec) { this.state = this.state.update(spec).state; }};
                const snapshot = (state, text, bodyEnd) => {
                    const {units, byteAt} = projectedOffsets(text);
                    const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
                    assert(forceParsing(view, units, 5000));
                    const spans = [];
                    highlightTree(syntaxTree(view.state), highlighter, (from, to, tag) => {
                        const a = byteAt(from), b = byteAt(to);
                        if (start <= a && b <= bodyEnd) spans.push([a, b, tag]);
                    });
                    return spans;
                };
                const retained = view.state;
                const before = snapshot(retained, source, end);
                snapshots.set(separator, before);
                const rawAt = source.indexOf('🦀') + '🦀'.length;
                const at = projectedOffsets(source.slice(0, rawAt)).units;
                const edit = [Buffer.byteLength(source.slice(0, rawAt)), '字'];
                source = source.slice(0, rawAt) + edit[1] + source.slice(rawAt);
                const next = retained.update({changes: {from: at, insert: edit[1]}}).state;
                const after = snapshot(next, source, end + Buffer.byteLength(edit[1]));
                assert.deepEqual(snapshot(retained, initial, end), before);
                console.log(JSON.stringify({name, wrapper, separator, initial, start, end, watched, edit, before, after}));
            }
            assert.notDeepEqual(snapshots.get(null), snapshots.get('||'));
            assert.deepEqual(snapshots.get('\n'), snapshots.get('||'));
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
