// Replay with Node and the directory of SHA-512-pinned npm archives.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert(process.argv.length === 3 || process.argv.slice(3).join() === 'frontmatter',
    'expected a directory of pinned npm archives and optional frontmatter');
const frontmatter = process.argv[3] === 'frontmatter';
const scratch = mkdtempSync(join(tmpdir(), 'xml-viewport-schema.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {forceParsing} = await load('@codemirror/language');
    const {xml} = await load('@codemirror/lang-xml');
    const {yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const {EditorState, Text} = await load('@codemirror/state');
    const xmlSupport = xml({
        autoCloseTags: false,
        elements: [{name: 'root', top: true, children: ['child'], attributes: ['flag'], textContent: ['yes']}, {name: 'child'}],
        attributes: [{name: 'flag', values: ['on', 'off']}, {name: 'id', global: true}],
    });
    const support = frontmatter ? yamlFrontmatter({content: xmlSupport}) : xmlSupport;
    const prefix = frontmatter ? '---\r\ntitle: 説明 😀\n---\r\n' : '';
    const cases = [
        ['top open', '<ro|', false],
        ['child open', '<root id="😀">\r\n  <ch|\n</root>', false],
        ['close name', '<root id="😀">\r\n</|>', false],
        ['attr name', '<root fl|></root>', false],
        ['attr value', '<root id="😀" flag="o|"></root>', false],
        ['text', '<root id="😀">\r\n\t|</root>', true],
        ['implicit text', '<root id="😀">\r\n\t|</root>', false],
        ['literal CR whitespace', '<root>\r \r\n\t|</root>', true],
        ['comment', '<root><!-- | --></root>', true],
    ].map(([name, marked, explicit]) => [name, prefix + marked, explicit]);
    if (frontmatter) cases.push(['header', prefix.replace('説明', '説|明') + '<root/>', true]);
    if (!frontmatter) cases.push(
        ['caret after content CR', '<root> \r|\n  </root>', true, ['||']],
        ['stored CR and LF below the cutoff', '<root>\r\n' + ' '.repeat(17) + '|</root>', true, [null]],
        ['stored CR and LF at the cutoff', '<root>\r\n' + ' '.repeat(18) + '|</root>', true, [null]],
    );
    for (const [name, marked, explicit, storedSeparators] of cases) for (const separator of storedSeparators ?? [null, '||']) {
        const at = marked.indexOf('|');
        const source = marked.replace('|', '');
        const lines = storedSeparators ? source.split('\n') : undefined;
        const doc = lines ? Text.of(lines) : separator === null ? source : Text.of(source.split(/\r?\n/));
        const {units, byteAt} = lines ? {
            units: doc.length,
            byteAt: pos => Buffer.byteLength(source.slice(0, pos)),
        } : projectedOffsets(source);
        const offset = lines ? at : projectedOffsets(source.slice(0, at)).units;
        const view = {state: EditorState.create({doc, extensions: [support,
            separator === null ? [] : EditorState.lineSeparator.of(separator)]}),
            dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, units, 5000));
        const [complete] = view.state.languageDataAt('autocomplete', offset, -1);
        const result = complete ? complete(new CompletionContext(view.state, offset, explicit)) : null;
        console.log(JSON.stringify({name, source, separator, explicit, at: byteAt(offset), result: result && {
            from: byteAt(result.from), to: result.to == null ? null : byteAt(result.to),
            options: result.options.map(({label, type, boost = 0}) => [label, type, boost]),
        }, lines}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
