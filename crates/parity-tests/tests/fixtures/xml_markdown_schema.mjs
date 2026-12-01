// Replay with Node, tar, gzip, and the directory of local SHA-512-pinned archives.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the local npm archive directory');
const scratch = mkdtempSync(join(tmpdir(), 'codemirror-xml-markdown-schema-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState} = await load('@codemirror/state');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {completeFromSchema, xmlLanguage} = await load('@codemirror/lang-xml');
    const configured = xmlLanguage.configure({}, 'xml-mounted');
    const complete = completeFromSchema([
        {name: 'root', top: true, children: ['leaf'], textContent: ['yes'], completion: {detail: 'Root'},
            attributes: [{name: 'mode', values: ['one', {label: 'two', type: 'enum', apply: '"second"'}]}]},
        {name: 'leaf', children: []},
    ], [{name: 'id', global: true}]);
    const extensions = [markdown({
        codeLanguages: label => label === 'mx' ? configured : null,
        defaultCodeLanguage: configured,
        completeHTMLTags: false,
    }), xmlLanguage.data.of({autocomplete: complete})];

    function inspect(raw, state, at, explicit, active, labels) {
        const sources = state.languageDataAt('autocomplete', at, -1);
        assert.deepEqual(sources, active ? [complete] : []);
        const result = sources[0]?.(new CompletionContext(state, at, explicit)) ?? null;
        assert.deepEqual(result?.options.map(({label}) => label) ?? null, labels);
        const {byteAt} = projectedOffsets(raw);
        return {source: raw, at: byteAt(at), result: result && {
            from: byteAt(result.from), to: result.to == null ? null : byteAt(result.to),
            options: result.options.map(({label, type = null, detail = null, apply = null, boost = 0}) =>
                ({label, type, detail, apply, boost})),
        }};
    }

    const named = text => `😀 Markdown\r\n\r\n\`\`\`mx options\r\n${text}\r\n\`\`\``;
    const quoted = text => `😀 Markdown\r\n\r\n> \`\`\`other\r\n> ${text.replaceAll('\r\n', '\r\n> ')}\r\n> \`\`\``;
    for (const [name, marked, explicit, active, labels, edit] of [
        ['named-root', named('<ro|'), false, true, ['root']],
        ['named-child', named('<root>\r\n<le|\r\n</root>'), false, true, ['leaf']],
        ['named-close', named('<root>😀\r\n</ro|>'), false, true, ['root>']],
        ['named-metadata', named('<root mo|/>'), false, true, ['id', 'mode']],
        ['quoted-value', quoted('<root id="😀"\r\n  mode="t|"/>'), false, true, ['"one"', '"two"'], ['😀', '鳥']],
        ['quoted-text-same-line', quoted('<root>  |</root>'), true, true, ['<leaf', 'yes']],
        ['quoted-text-next-line', quoted('<root>\r\n  |</root>'), true, true, ['<leaf']],
        ['quoted-value-crosses-prefix', quoted('<root mode="😀\r\n  t|"/>'), false, true, ['"one"', '"two"']],
        ['quoted-fence-marker', quoted('<root/>') + '|', true, false, null],
        ['outside', '😀 Mark|down\r\n\r\n' + named('<root/>'), true, false, null],
    ]) {
        const source = marked.replace('|', '');
        const state = EditorState.create({doc: source, extensions});
        const at = marked.slice(0, marked.indexOf('|')).replace(/\r\n/g, '\n').length;
        const before = inspect(source, state, at, explicit, active, labels);
        let after = null;
        if (edit) {
            const [needle, insert] = edit;
            const from = state.doc.toString().lastIndexOf(needle, at), to = from + needle.length;
            const transaction = state.update({changes: {from, to, insert}});
            after = inspect(projectInput(source, transaction), transaction.state,
                transaction.changes.mapPos(at), explicit, active, labels);
            const {byteAt} = projectedOffsets(source);
            after.change = [byteAt(from), byteAt(to), insert];
        }
        // The pinned tree can replace through a quote prefix. Native completion
        // rejects such an edit to preserve the text outside the XML segments.
        const crossesGap = name === 'quoted-value-crosses-prefix';
        console.log(JSON.stringify({name, explicit, active, crossesGap, before, after}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
