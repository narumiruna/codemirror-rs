// Replay with Node, tar, gzip, and the directory of local SHA-512-pinned archives.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync, symlinkSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const root = mkdtempSync(join(tmpdir(), 'xml-indent-cr.'));
const path = process.env.PATH;
try {
    symlinkSync('/usr/bin/tar', join(root, 'tar'));
    symlinkSync('/usr/bin/gzip', join(root, 'gzip'));
    process.env.PATH = root; // Disable the loader's download fallback.
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {xmlLanguage} = await load('@codemirror/lang-xml');
    const {EditorState} = await load('@codemirror/state');
    const {getIndentation, IndentContext} = await load('@codemirror/language');

    function measure(state, source) {
        const {byteAt, units} = projectedOffsets(source);
        assert.equal(state.doc.length, units);
        assert.equal(state.doc.toString(), source.replace(/\r\n?/g, '\n'));
        const queries = [];
        for (let number = 1; number <= state.doc.lines; number++) {
            const {from} = state.doc.line(number);
            const indent = getIndentation(state, from);
            queries.push([byteAt(from), null, indent]);
            if (number > 1) {
                const prev = state.doc.line(number - 1).from;
                const context = new IndentContext(state, {
                    overrideIndentation: at => at === prev ? 8 : -1,
                });
                queries.push([byteAt(from), byteAt(prev), getIndentation(context, from)]);
            }
        }
        return {source, queries};
    }

    const cases = [
        ['element and tag columns', '  <outer>\r\t😀 <名\r\n    attr="é"\r  >\n  text\r  </名\r\n  >\r  </outer>', '  <outer>', '    <outer>'],
        ['empty logical lines before a closer', '<outer>\r  \r</outer>', '  ', '\t'],
        ['CRLF to lone CR', '  <outer>\r\n    <名\r\n      attr="😀"\n    />\n  </outer>', '\r\n', '\r'],
    ];
    for (const [name, source, remove, insert] of cases) {
        const create = doc => EditorState.create({doc, extensions: xmlLanguage});
        const state = create(source);
        const index = source.indexOf(remove);
        assert(index >= 0);
        const prefix = source.slice(0, index);
        const from = projectedOffsets(prefix).units;
        const to = from + projectedOffsets(remove).units;
        const next = state.update({changes: {from, to, insert}}).state;
        const afterSource = prefix + insert + source.slice(index + remove.length);
        const after = measure(next, afterSource);
        assert.deepEqual(after, measure(create(afterSource), afterSource));
        const at = Buffer.byteLength(prefix);
        console.log(JSON.stringify({name, before: measure(state, source),
            edit: [at, at + Buffer.byteLength(remove), insert], after}));
    }
} finally {
    if (path === undefined) delete process.env.PATH;
    else process.env.PATH = path;
    rmSync(root, {recursive: true, force: true});
}
