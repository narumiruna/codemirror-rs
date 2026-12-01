// Offline replay: bwrap --unshare-net --dev-bind / / -- node crates/legacy-modes/tests/fixtures/sql_delimiter_indent.mjs <archive directory>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {dirname, join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'supply a directory of pinned npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'legacy-sql-delimiter-indent.'));
try {
    const {pins, install, load} = pinnedModules(archives, scratch);
    for (const name of ['@codemirror/legacy-modes', '@codemirror/streamparser']) {
        const file = `${name.split('/').at(-1)}-${pins.get(name).version}.tgz`;
        const archive = join(archives, name.replace('/', '__'), file);
        assert.ok(existsSync(archive), `missing local archive: ${archive}`);
    }
    const root = dirname(install('@codemirror/legacy-modes').path);
    const {StringStream} = await load('@codemirror/streamparser');
    const {sql, ...stock} = await import(pathToFileURL(join(root, 'mode', 'sql.js')));
    const edit = scalar => `select concat('${scalar}', nested(1,\r\n2\r\n),\r\n3\r\n);\r\nselect 4;`;
    for (const [id, source, tabSize = 4, unit = 2] of [
        ['edit-bmp', edit('β')],
        ['edit-supplementary', edit('🧪')],
        ['tab-absorbs-width', "select '🧪'\t, fn(1,\n2\n)\nselect 3"],
        ['tab-crosses-stop', "select '🧪x'\t, fn(1,\n2\n)\nselect 3"],
        ['wide-tab-and-two-scalars', "\tselect '🧪😺', fn(1,\n2\n)\nselect 3", 8, 3],
        ['same-line-comment-precedes-opener', 'select /* 🧪 */ fn(1,\n2\n)\nselect 3'],
        ['comment-does-not-align', "\tselect '🧪', fn(/* note */\n1,\n2\n)\nselect 3", 8, 3],
        ['supplementary-after-opener', "select fn('🧪',\n2\n)\nselect 3"],
        ['square-brackets', "select '🧪', values[1,\n2\n]\nselect 3"],
    ]) {
        const row = parser => {
            const state = parser.startState(unit);
            const indents = [], strings = [];
            let offset = 0;
            for (const segment of source.split(/(?<=\n)/)) {
                const line = segment.replace(/\r?\n$/, '');
                indents.push([offset, parser.indent(state, line.trimStart(), {unit})]);
                const stream = new StringStream(line, tabSize, unit);
                while (!stream.eol()) {
                    stream.start = stream.pos;
                    const style = parser.token(stream, state);
                    assert.ok(stream.pos > stream.start && stream.pos <= line.length, id);
                    if (style === 'string') {
                        strings.push([offset + Buffer.byteLength(line.slice(0, stream.start)),
                            offset + Buffer.byteLength(line.slice(0, stream.pos))]);
                    }
                }
                offset += Buffer.byteLength(segment);
            }
            return {indents, strings};
        };
        const expected = row(sql({}));
        const exports = id === 'square-brackets' ? ['standardSQL', 'pgSQL'] : Object.keys(stock);
        for (const name of exports) assert.deepEqual(row(stock[name]), expected, `${name}: ${id}`);
        console.log(JSON.stringify({id, source, tabSize, unit, exports, ...expected}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
