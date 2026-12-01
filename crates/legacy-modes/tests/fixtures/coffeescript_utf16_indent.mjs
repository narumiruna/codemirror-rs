// Replay: node crates/legacy-modes/tests/fixtures/coffeescript_utf16_indent.mjs <archive directory>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {homedir} from 'node:os';
import {dirname, join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'supply a directory of pinned npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(homedir(), '.cache', 'legacy-coffeescript-indent.'));
try {
    const {pins, install, load} = pinnedModules(archives, scratch);
    // Require both archives before install so the loader cannot download them.
    for (const name of ['@codemirror/legacy-modes', '@codemirror/streamparser']) {
        const file = `${name.split('/').at(-1)}-${pins.get(name).version}.tgz`;
        const archive = join(archives, name.replace('/', '__'), file);
        assert.ok(existsSync(archive), `missing local archive: ${archive}`);
    }
    const root = dirname(install('@codemirror/legacy-modes').path);
    const {coffeeScript} = await import(pathToFileURL(join(root, 'mode', 'coffeescript.js')));
    const {StringStream} = await load('@codemirror/streamparser');
    const call = (prefix, gap = ' ') => `render "${prefix}",${gap}call(first,\r\n  second\r\n  )\r\nnext`;
    for (const [id, source, tabSize = 4, unit = 2] of [
        ['edit-bmp', call('β')],
        ['edit-supplementary', call('🧪')],
        ['aligned-square', 'render "🧪😺", values[first +\n  second\n  ]'],
        ['aligned-brace', 'render "🧪", {title: first,\n  size: second\n  }'],
        ['nested-call', 'render "🧪", {items: call(first,\n    second),\n  }'],
        ['tab-crosses-stop', call('🧪', '\t')],
        ['tab-absorbs-width', call('🧪', ' \t')],
        ['wide-tab-crosses-stop', 'render "🧪",    \tcall(first,\n   second\n   )', 8, 3],
        ['unaligned', 'render "🧪", call(\n  first\n  )'],
        ['comment-does-not-align', 'render "🧪", call( # note\n  first\n  )'],
        ['supplementary-after-opener', 'call("🧪",\n  second\n  )'],
    ]) {
        const state = coffeeScript.startState(unit);
        const indents = [];
        const lines = source.split(/(\r?\n)/);
        let offset = 0;
        for (let i = 0; i < lines.length; i += 2) {
            const line = lines[i];
            indents.push([offset, coffeeScript.indent(state, line.trimStart(), {unit})]);
            const stream = new StringStream(line, tabSize, unit);
            while (!stream.eol()) {
                stream.start = stream.pos;
                coffeeScript.token(stream, state);
                assert.ok(stream.pos > stream.start && stream.pos <= line.length, id);
            }
            offset += Buffer.byteLength(line) + (lines[i + 1]?.length ?? 0);
        }
        console.log(JSON.stringify({id, source, tabSize, unit, indents}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
