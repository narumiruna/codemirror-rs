// Replay: node crates/legacy-modes/tests/fixtures/xml_indent_columns.mjs ARCHIVES
import assert from 'node:assert/strict';
import {accessSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {dirname, join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'supply a directory of pinned npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'legacy-xml-indent-columns.'));
try {
    const {pins, install, load} = pinnedModules(archives, scratch);
    // Require both local archives before the installer can try a download.
    for (const name of ['@codemirror/legacy-modes', '@codemirror/streamparser']) {
        const file = `${name.split('/').at(-1)}-${pins.get(name).version}.tgz`;
        accessSync(join(archives, name.replace('/', '__'), file));
    }
    const root = dirname(install('@codemirror/legacy-modes').path);
    const {mkXML, xml, html} = await import(pathToFileURL(join(root, 'mode', 'xml.js')));
    const {StringStream} = await load('@codemirror/streamparser');
    const attribute = scalar => `<root>\r\n\t<item a${scalar}="first\r\nsecond" />\r\n</root>`;
    const fixed = {multilineTagIndentPastTag: false, multilineTagIndentFactor: 3};
    for (const [id, source, mode = 'xml', config = {}, tabSize = 4, unit = 2] of [
        ['ascii', 'text<item\nname="yes" />'],
        ['two-unit-name', '\t<item𐐀\nname="yes" />'],
        ['inline-tag', '🧪<item\nname="yes" />'],
        ['tab-absorbs-width', 'x🧪\t<item\nname="yes" />'],
        ['tab-crosses-stop', 'xy🧪\t<item\nname="yes" />'],
        ['edit-bmp', attribute('β')],
        ['edit-supplementary', attribute('🧪')],
        ['inline-string-fallback', '🧪<item a🧪="first\nsecond" />'],
        ['html-attributes', '🧪<img𐐀\nalt="test" />', 'html'],
        ['fixed-indent', '🧪<item𐐀\nname="yes" />', 'configured', fixed],
        ['fixed-indent-wide-tab', '123456🧪\t<item𐐀\nname="yes" />', 'configured', fixed, 8, 3],
    ]) {
        const parser = mode === 'xml' ? xml : mode === 'html' ? html : mkXML(config);
        const state = parser.startState(unit);
        const indents = [];
        let offset = 0;
        for (const segment of source.split(/(?<=\n)/)) {
            const line = segment.replace(/\r?\n$/, '');
            indents.push([offset, parser.indent(state, line.trimStart(), {unit})]);
            const stream = new StringStream(line, tabSize, unit);
            while (!stream.eol()) {
                stream.start = stream.pos;
                parser.token(stream, state);
                assert.ok(stream.pos > stream.start && stream.pos <= line.length, id);
            }
            offset += Buffer.byteLength(segment);
        }
        console.log(JSON.stringify({id, source, mode, config, tabSize, unit, indents}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
