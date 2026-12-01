// Replay with Node and the directory of SHA-512-pinned npm archives.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of pinned archives');
const root = mkdtempSync(join(tmpdir(), 'mounted-stylesheet-lines.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {css, cssCompletionSource} = await load('@codemirror/lang-css');
    const {less, lessCompletionSource} = await load('@codemirror/lang-less');
    const {sass, sassCompletionSource} = await load('@codemirror/lang-sass');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const {EditorState, Text} = await load('@codemirror/state');
    const {foldable, forceParsing, getIndentation, LanguageDescription, syntaxTree} = await load('@codemirror/language');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {highlightTree, tags} = await load('@lezer/highlight');
    const watch = ['lineComment', 'blockComment', 'string'];
    const highlighter = {style: styles => watch.find(name => styles.includes(tags[name])) ?? null};
    const tag = (name, support) => LanguageDescription.of({name, support});
    const header = '---\r\ntitle: 説明 😀\n---\r\n';

    for (const [name, support, complete, marker, body] of [
        ['css', css(), cssCompletionSource, '--ba)', ':root {\r\n  --base: 1px;\r\n  content: "舟😀\rtext";\r\n    width:\r var(--ba);\r\n}\n'],
        ['less', less(), lessCompletionSource, '@ba;', '@base: 1px;\r\n.a {\r\n  // 舟😀\r  @inner: 2px;\r\n    width:\r @ba;\n}\r\n'],
        ['scss', sass(), sassCompletionSource, '$ba;', '$base: 1px;\r\n.a {\r\n  // 舟😀\r  $inner: 2px;\r\n    width:\r $ba;\n}\r\n'],
        ['sass', sass({indented: true}), sassCompletionSource, '$ba\n', '$base: 1px\r\n.a\r\n  // 舟😀\r  $inner: 2px\r\n  width: $ba\n.b\n  width: $ba\n'],
    ]) for (const [mount, prefix, suffix, extension] of [
        ['markdown', '# 説明 😀\r\n\r\n```' + name + '\n', '```\r\n', markdown({codeLanguages: [tag(name, support)]})],
        ['frontmatter', header, '', yamlFrontmatter({content: support})],
    ]) for (const separator of [null, '\n', '||']) {
        const source = prefix + body + suffix;
        const start = Buffer.byteLength(prefix);
        const end = Buffer.byteLength(prefix + body.trimEnd());
        const edit = [Buffer.byteLength(source.slice(0, source.indexOf('舟'))), Buffer.byteLength('舟'), '猫字'];
        const state = EditorState.create({
            doc: separator === null ? source : Text.of(source.split(/\r?\n/)),
            extensions: [extension, separator === null ? [] : EditorState.lineSeparator.of(separator)],
        });
        function snapshot(before, original, bodyEnd) {
            const {units, byteAt} = projectedOffsets(original);
            const view = {state: before, dispatch(spec) { this.state = this.state.update(spec).state; }};
            assert(forceParsing(view, units, 5_000));
            const {state} = view;
            const highlights = [], lines = [];
            highlightTree(syntaxTree(state), highlighter, (from, to, style) => {
                const a = byteAt(from), b = byteAt(to);
                if (start <= a && b <= bodyEnd) highlights.push([a, b, style]);
            });
            for (let n = 1; n <= state.doc.lines; n++) {
                const {from, to} = state.doc.line(n);
                const a = byteAt(from), b = byteAt(to);
                if (a < start || b > bodyEnd) continue;
                const fold = foldable(state, from, to);
                lines.push([a, b, a === start ? null : getIndentation(state, from),
                    fold && [byteAt(fold.from), byteAt(fold.to)]]);
            }
            const at = state.doc.toString().lastIndexOf(marker) + marker.length - 1;
            const result = complete(new CompletionContext(state, at, false));
            assert(result && result.options.length);
            return {highlights, lines, completion: [byteAt(at), byteAt(result.from), result.options.map(o => [o.label, o.type])]};
        }
        const prior = snapshot(state, source, end);
        const at = projectedOffsets(source.slice(0, source.indexOf('舟'))).units;
        const edited = source.replace('舟', edit[2]);
        const after = snapshot(state.update({changes: {from: at, to: at + 1, insert: edit[2]}}).state,
            edited, end - edit[1] + Buffer.byteLength(edit[2]));
        assert.deepEqual(snapshot(state, source, end), prior);
        console.log(JSON.stringify({name, mount, separator, source, edit, edited, before: prior, after}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
