// Replay: node crates/legacy-modes/tests/fixtures/go_delimiter_indent.mjs <archive directory>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {homedir} from 'node:os';
import {dirname, join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'supply a directory of pinned npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(homedir(), '.cache', 'legacy-go-delimiter-indent.'));
try {
    const {pins, install, load} = pinnedModules(archives, scratch);
    // These are the legacy package and its only dependency. Require both before install.
    for (const name of ['@codemirror/legacy-modes', '@codemirror/streamparser']) {
        const file = `${name.split('/').at(-1)}-${pins.get(name).version}.tgz`;
        const archive = join(archives, name.replace('/', '__'), file);
        assert.ok(existsSync(archive), `missing local archive: ${archive}`);
    }
    const root = dirname(install('@codemirror/legacy-modes').path);
    const {go} = await import(pathToFileURL(join(root, 'mode', 'go.js')));
    const {StringStream} = await load('@codemirror/streamparser');
    const edit = prefix => `// marker 🧪\r\nfunc run() {\r\n\tf("${prefix}", \t g(x,\r\nnext,\r\n),\r\n)\r\n}\r\n// after`;
    for (const [id, source, tabSize = 4, unit = 2] of [
        ['edit-bmp', edit('β')],
        ['edit-supplementary', edit('🧪')],
        ['two-supplementary-scalars', 'f("🧪😺", g(first,\nnext,\n),\n)\n// after'],
        ['tab-absorbs-width', 'f("🧪",\tg(first,\nnext,\n),\n)\n// after'],
        ['wide-tab-stop', edit('🧪'), 8, 3],
        ['wide-tab-bmp-control', edit('β'), 8, 3],
        ['plain-nested-call', 'f("z", g(first,\nnext,\n),\n)\n// after'],
        ['aligned-square', 'f("🧪", values[1:\n2],\n)\n// after'],
        ['aligned-brace', 'f("🧪", []int{1,\n2,\n},\n)\n// after'],
        ['unaligned-call', 'f("🧪", g(\nfirst,\n),\n)\n// after'],
        ['comment-does-not-align', 'f("🧪", g( // note\nfirst,\n),\n)\n// after'],
        ['supplementary-after-opener', 'f("🧪",\nnext,\n)\n// after'],
        ['supplementary-in-comment-before-opener', 'f(/* 🧪 */ g(first,\nnext,\n),\n)\n// after'],
        ['aligned-switch-case', '\tswitch "🧪" { case 1:\n\t\tf()\n\tdefault:\n\t\tg()\n\t}\n// after'],
        ['adjacent-case-keeps-line-indent', '\tswitch "🧪" { case 1:\n\tdefault:\n\t\tg()\n\t}\n// after'],
        ['unterminated-string-suspends-indent', 'f(`🧪\nstill a string`,\nnext,\n)\n// after'],
    ]) {
        const state = go.startState(unit);
        const indents = [];
        let offset = 0;
        for (const segment of source.split(/(?<=\n)/)) {
            const line = segment.replace(/\r?\n$/, '');
            indents.push([offset, go.indent(state, line.trimStart(), {unit})]);
            const stream = new StringStream(line, tabSize, unit);
            while (!stream.eol()) {
                stream.start = stream.pos;
                go.token(stream, state);
                assert.ok(stream.pos > stream.start && stream.pos <= line.length, id);
            }
            offset += Buffer.byteLength(segment);
        }
        console.log(JSON.stringify({id, source, tabSize, unit, indents}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
