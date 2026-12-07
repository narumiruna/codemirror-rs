// Capture with Node and the directory of SHA-512-pinned npm archives.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'supply the local npm archive directory');
const scratch = mkdtempSync(join(tmpdir(), 'xml-markdown-schema-boundary.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {completeFromSchema, xmlLanguage} = await load('@codemirror/lang-xml');
    const {yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const {EditorState} = await load('@codemirror/state');
    const xml = xmlLanguage.configure({}, 'mounted-xml');
    const md = markdown({codeLanguages: info => info === 'mx' ? xml : null,
        defaultCodeLanguage: xml, completeHTMLTags: false});
    const extensions = {markdown: md, xml, frontmatter: yamlFrontmatter({content: xml})};
    const complete = completeFromSchema([
        {name: 'root', top: true, children: ['leaf']},
        {name: 'leaf'},
    ], []);
    const prefix = 'é😀 Markdown\r\n\r\n';
    const named = body => `${prefix}\`\`\`mx\r\n${body}\r\n\`\`\`\r\nAfter`;
    const quoted = body => `${prefix}> \`\`\`other\r\n> ${body.replaceAll('\r\n', '\r\n> ')}\r\n> \`\`\``;
    const cases = [
        ['named final self-closing tag', 'markdown', named('<root id="鳥😀"/>|'), ' '],
        ['named final text', 'markdown', named('魚😀|')],
        ['named text before final blank line', 'markdown', named('魚😀|\r\n')],
        ['quoted final close tag', 'markdown', quoted('<root>\r\n  <leaf/>\r\n</root>|')],
        ['quoted earlier segment end', 'markdown', quoted('<root/>|\r\n<leaf/>')],
        ['quoted unfinished element', 'markdown', quoted('<root>\r\n  鳥😀|'), '</root>'],
        ['quoted partial close tag', 'markdown', quoted('<root>\r\n</roo|')],
        ['unclosed named fence at EOF', 'markdown', `${prefix}\`\`\`mx\r\n<root/>|`],
        ['unclosed quoted fence before host text', 'markdown', `${prefix}> \`\`\`other\r\n> <root/>|\r\nOutside`],
        ['unclosed fence in a continuing list', 'markdown', `${prefix}- \`\`\`mx\r\n  <root/>|\r\n- next`],
        ['unclosed fence at the end of a list', 'markdown', `${prefix}- \`\`\`mx\r\n  <root/>|`],
        ['indented XML in a continuing quote', 'markdown', `${prefix}>     <root/>|\r\n>\r\n> next`],
        ['standalone XML at EOF', 'xml', '<root id="鳥😀"/>|'],
        ['XML front matter body at EOF', 'frontmatter', '---\r\ntitle: 鳥😀\r\n---\r\n<root/>|'],
    ];
    function inspect(state, source, at) {
        const {byteAt} = projectedOffsets(source);
        const registered = state.languageDataAt('autocomplete', at, -1);
        assert.deepEqual(registered, [complete]);
        const results = [false, true].map(explicit => {
            const result = registered[0](new CompletionContext(state, at, explicit));
            return result && {
                from: byteAt(result.from),
                to: result.to == null ? null : byteAt(result.to),
                options: result.options.map(({label, type, boost = 0}) => [label, type, boost]),
            };
        });
        return {source, at: byteAt(at), results};
    }
    for (const [name, host, marked, insert] of cases) {
        const index = marked.indexOf('|');
        const at = projectedOffsets(marked.slice(0, index)).units;
        const source = marked.replace('|', '');
        const state = EditorState.create({doc: source, extensions: [extensions[host],
            xmlLanguage.data.of({autocomplete: complete})]});
        const before = inspect(state, source, at);
        let after = null, edit = null;
        if (insert != null) {
            const transaction = state.update({changes: {from: at, insert}});
            // Keep the caret before the added space, or move it past the new close tag.
            const head = transaction.changes.mapPos(at, insert === ' ' ? -1 : 1);
            edit = [before.at, insert];
            after = inspect(transaction.state, projectInput(source, transaction), head);
        }
        console.log(JSON.stringify({name, host, before, edit, after}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
