// Replay with Node and the directory of SHA-512-pinned npm archives.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of pinned archives');
const root = mkdtempSync(join(tmpdir(), 'mounted-stylesheet-sources.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {css, cssCompletionSource} = await load('@codemirror/lang-css');
    const {less, lessCompletionSource} = await load('@codemirror/lang-less');
    const {sass, sassCompletionSource} = await load('@codemirror/lang-sass');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const {EditorState, Text} = await load('@codemirror/state');
    const {forceParsing, LanguageDescription} = await load('@codemirror/language');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const header = '---\r\ntitle: 説明 😀\n---\r\n';

    for (const [name, support, complete, marker, body] of [
        ['css', css(), cssCompletionSource, '--ba)', ':root {\r\n  --base: 1px;\n  /* 舟😀 */\r  width: var(--ba);\r\n}\n'],
        ['less', less(), lessCompletionSource, '@ba;', '@base: 1px;\r\n.a {\r\n  // 舟😀\r  @inner: 2px;\r\n  width: @ba;\n}\r\n'],
        ['scss', sass(), sassCompletionSource, '$ba;', '$base: 1px;\r\n.a {\r\n  // 舟😀\r  $inner: 2px;\r\n  width: $ba;\n}\r\n'],
        ['sass', sass({indented: true}), sassCompletionSource, '$ba\n', '$base: 1px\r\n.a\r\n  // 舟😀\r  $inner: 2px\r\n  width: $ba\n.b\n  width: $ba\n'],
    ]) for (const installed of [false, true]) for (const mount of (name === 'css'
        ? ['markdown', 'frontmatter', 'markdown-html'] : ['markdown', 'frontmatter'])) {
        const description = LanguageDescription.of({name, support});
        const markdownHost = markdown({codeLanguages: [description]});
        const wrapper = mount === 'frontmatter' ? yamlFrontmatter({content: installed ? support : support.language})
            : [markdownHost, installed ? support.support : []];
        const heading = '# 説明 😀\r\n\r\n';
        const source = mount === 'frontmatter' ? header + body : mount === 'markdown-html'
            ? heading + '<style>\n' + body + '</style>\n' : heading + '```' + name + '\n' + body + '```\r\n';
        for (const separator of [null, '||']) {
            const {units, byteAt} = projectedOffsets(source);
            const view = {state: EditorState.create({
                doc: separator === null ? source : Text.of(source.split(/\r?\n/)),
                extensions: [wrapper, separator === null ? [] : EditorState.lineSeparator.of(separator)],
            }), dispatch(spec) { this.state = this.state.update(spec).state; }};
            assert(forceParsing(view, units, 5_000));
            const {state} = view;
            const doc = state.doc.toString();
            const at = doc.lastIndexOf(marker) + marker.length - 1;
            const outside = doc.indexOf('説明');
            assert(outside >= 0);
            function read(pos) {
                const sources = state.languageDataAt('autocomplete', pos, -1).filter(source => source === complete);
                const results = sources.map(source => {
                    const result = source(new CompletionContext(state, pos, false));
                    return result && [byteAt(result.from), result.options.map(o => [o.label, o.type])];
                });
                return {count: sources.length, results};
            }
            const query = read(at);
            // The default HTML support in Markdown already installs one CSS source.
            assert.equal(query.count, Number(installed) + Number(mount !== 'frontmatter' && name === 'css'));
            assert.equal(read(outside).count, 0);
            console.log(JSON.stringify({name, mount, separator, installed, source, at: byteAt(at),
                outside: byteAt(outside), wordChars: state.languageDataAt('wordChars', at, -1), query}));
        }
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
