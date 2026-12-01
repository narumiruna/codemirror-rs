// Replay: node crates/legacy-modes/tests/fixtures/cypher_utf16_indent.mjs <archive directory>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {homedir} from 'node:os';
import {dirname, join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'supply a directory of pinned npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(homedir(), '.cache', 'legacy-cypher-indent.'));
try {
    const {pins, install, load} = pinnedModules(archives, scratch);
    // Require both archives before install so the loader cannot download them.
    for (const name of ['@codemirror/legacy-modes', '@codemirror/streamparser']) {
        const file = `${name.split('/').at(-1)}-${pins.get(name).version}.tgz`;
        const archive = join(archives, name.replace('/', '__'), file);
        assert.ok(existsSync(archive), `missing local archive: ${archive}`);
    }
    const root = dirname(install('@codemirror/legacy-modes').path);
    const {cypher} = await import(pathToFileURL(join(root, 'mode', 'cypher.js')));
    const {StringStream} = await load('@codemirror/streamparser');
    const edit = (text, gap = ' ') => `MATCH (n)\r\n\tRETURN coalesce("${text}",${gap}trim(n.title,\r\nnext,\r\n),\r\n)\r\nRETURN n`;
    const unaligned = '\tRETURN coalesce("🧪", trim( // comment\nnext\n)\n)';
    for (const [id, source, tabSize = 4, unit = 2, override = null] of [
        ['edit-bmp', edit('β')],
        ['edit-supplementary', edit('🧪')],
        ['two-supplementary-scalars', edit('🧪😺')],
        ['tab-crosses-stop', edit('🧪😺', ' \t')],
        ['tab-absorbs-width', edit('🧪', ' \t')],
        ['wide-tab-and-unit', edit('🧪'), 8, 3],
        ['square-close', 'RETURN "🧪", [first,\n]\nRETURN 0'],
        ['brace-close-lone-cr', 'RETURN "🧪", {title: n\r}\rRETURN n'],
        ['pattern-realigns', 'RETURN "🧪", [first, second,\nthird,\n]\nRETURN 0'],
        ['pattern-realigns-on-later-line', 'RETURN [first,\n  "🧪", third,\nnext,\n]'],
        ['unaligned', unaligned],
        ['unaligned-overridden', unaligned, 8, 3, 11],
        ['aligned-overridden', edit('🧪'), 8, 3, 11],
        ['supplementary-after-opener', 'RETURN coalesce("🧪",\nnext,\n)'],
    ]) {
        const state = cypher.startState(unit);
        const indents = [];
        const lines = source.split(/(\r\n?|\n)/);
        let offset = 0;
        for (let i = 0; i < lines.length; i += 2) {
            const line = lines[i];
            indents.push([offset, cypher.indent(state, line.trimStart(), {unit})]);
            const stream = new StringStream(line, tabSize, unit, override);
            while (!stream.eol()) {
                stream.start = stream.pos;
                cypher.token(stream, state);
                assert.ok(stream.pos > stream.start && stream.pos <= line.length, id);
            }
            offset += Buffer.byteLength(line) + (lines[i + 1]?.length ?? 0);
        }
        console.log(JSON.stringify({id, source, tabSize, unit, override, indents}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
