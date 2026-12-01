// Replay: node crates/legacy-modes/tests/fixtures/simple_mode_utf16_dedent.mjs <archive directory>
// Put a failing curl on PATH to disable the pinned loader's download fallback.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {homedir} from 'node:os';
import {dirname, join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'supply a directory of pinned npm archives');
const scratch = mkdtempSync(join(homedir(), '.cache', 'simple-mode-dedent-pins.'));
try {
    const {install, load} = pinnedModules(resolve(process.argv[2]), scratch);
    const root = dirname(install('@codemirror/legacy-modes').path);
    const {simpleMode} = await import(pathToFileURL(join(root, 'mode', 'simple-mode.js')));
    const {StringStream} = await load('@codemirror/streamparser');
    const {EditorState} = await load('@codemirror/state');
    const {StreamLanguage, getIndentation} = await load('@codemirror/language');
    const mode = simpleMode({start: [
        {regex: /\{/, indent: true},
        {regex: /🦀/u, dedent: true},
        {regex: /[\uD800-\uDBFF]/, dedent: true},
        {regex: /[\uDC00-\uDFFF]/u, dedent: true},
        {regex: /\]/, dedent: true},
        {regex: /!/, dedent: true, dedentIfLineStart: false},
    ]});
    const prefix = '{\n  {\n    {\n';
    const raw = mode.startState(2);
    for (const line of prefix.split('\n')) {
        const stream = new StringStream(line, 4, 2);
        while (!stream.eol()) {
            stream.start = stream.pos;
            mode.token(stream, raw);
            assert.ok(stream.pos > stream.start);
        }
    }
    const language = StreamLanguage.define(mode);
    let state = EditorState.create({doc: prefix, extensions: [language.extension]});
    const queries = ['😀]', '😀', '🦀', '🦀]', '😀🦀', '😀x]', ']', '!😀', 'é', ''].map(after => {
        const indent = mode.indent(raw, after);
        state = state.update({changes: {from: prefix.length, to: state.doc.length, insert: after}}).state;
        assert.equal(getIndentation(state, prefix.length), indent, after);
        return [after, indent];
    });
    console.log(JSON.stringify({prefix, queries}));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
