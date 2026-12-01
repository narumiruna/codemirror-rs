// Capture: node crates/legacy-modes/tests/fixtures/cmake_supplementary_prefix.mjs <archive directory>
// CMake source is passed to the tokenizer as text. It is never executed.
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {homedir} from 'node:os';
import {dirname, join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'supply a directory of pinned npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(homedir(), '.cache', 'legacy-cmake-prefix.'));
try {
    const {pins, install, load} = pinnedModules(archives, scratch);
    // These pins cover the legacy package and its only dependency. Check both before install.
    for (const name of ['@codemirror/legacy-modes', '@codemirror/streamparser']) {
        const file = `${name.split('/').at(-1)}-${pins.get(name).version}.tgz`;
        const archive = join(archives, name.replace('/', '__'), file);
        assert.ok(existsSync(archive), `missing local archive: ${archive}`);
    }
    const root = dirname(install('@codemirror/legacy-modes').path);
    const {cmake} = await import(pathToFileURL(join(root, 'mode', 'cmake.js')));
    const {StringStream} = await load('@codemirror/streamparser');
    const edit = prefix => `# comment 🧪\r\n${prefix}message(STATUS "hello")\r\nset(NAME demo)`;
    for (const [id, source] of [
        ['edit-bmp', edit('β')],
        ['edit-supplementary', edit('🧪')],
        ['after-tab', '\t🧪\tmessage (STATUS "hello")'],
        ['two-scalars', '🧪😺x()'],
        ['plain-argument', 'set(NAME 🧪item-name)'],
        ['terminal-scalar', 'set(NAME 🧪)\n🧪'],
        ['no-command', '🧪xx  ()'],
        ['another-token', '🧪"${NAME}"'],
        ['in-continued-string', 'message("before\n🧪next ${NAME}")'],
    ]) {
        const state = cmake.startState(2);
        const tokens = [];
        let offset = 0;
        for (const segment of source.split(/(?<=\n)/)) {
            const line = segment.replace(/\r?\n$/, '');
            // Assign a whole scalar to the token that contains its first code unit.
            const bytes = [offset];
            for (const scalar of line) {
                const end = bytes.at(-1) + Buffer.byteLength(scalar);
                for (let i = 0; i < scalar.length; i++) bytes.push(end);
            }
            const stream = new StringStream(line, 4, 2);
            while (!stream.eol()) {
                stream.start = stream.pos;
                const style = cmake.token(stream, state);
                assert.ok(stream.pos > stream.start && stream.pos <= line.length, id);
                const from = bytes[stream.start], to = bytes[stream.pos];
                if (from !== to) tokens.push([from, to, style ?? null]);
            }
            offset += Buffer.byteLength(segment);
        }
        console.log(JSON.stringify({id, source, tokens}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
