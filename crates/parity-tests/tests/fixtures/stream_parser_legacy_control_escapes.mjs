// Replay: node crates/parity-tests/tests/fixtures/stream_parser_legacy_control_escapes.mjs <archive directory>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {homedir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of npm archives');
const archives = resolve(process.argv[2]);
const root = mkdtempSync(join(homedir(), '.cache', 'stream-legacy-control-escapes.'));
try {
    const {pins, load} = pinnedModules(archives, root);
    const name = '@codemirror/streamparser';
    // This package has no dependencies. Require the local archive before loading it.
    const archive = join(archives, '@codemirror__streamparser', `streamparser-${pins.get(name).version}.tgz`);
    assert.ok(existsSync(archive), `missing local archive: ${archive}`);
    const {StringStream} = await load(name);
    const R = String.raw;
    function record(source, flags, inputs, {pos = 0, consume = true, lastIndex = 0} = {}) {
        for (const text of inputs) {
            const regex = new RegExp(source, flags);
            const stream = new StringStream(text, 4, 2);
            stream.pos = pos;
            regex.lastIndex = lastIndex;
            const match = stream.match(regex, consume);
            const result = match && (regex.global ? match : [match.index, ...match]);
            console.log(JSON.stringify({source, flags, text, pos, consume, lastIndex,
                result, end: stream.pos, lastAfter: regex.lastIndex}));
        }
    }

    record(R`^(\cA)(\cz)$`, '', ['\x01\x1a', 'AcZ']);
    record(R`^[\cA-\cC]$`, 'iu', ['\x01', '\x03', '\x04']);
    record(R`^(\c0)$`, '', ['\\c0', 'c0', '\x10']);
    record(R`^\c+$`, 'i', ['\\c', '\\cCC', '\\c\\c', 'c']);
    record(R`^\c_?$`, '', ['\\c', '\\c_', '\x1f']);
    record(R`^\c(?<tail>a)$`, '', ['\\ca', 'ca', '\x01']);
    record(R`^\c\[\]$`, '', ['\\c[]', 'c[]']);
    record(R`^\\c0$`, '', ['\\c0', '\x10']);
    record(R`^[\c0\c9\c_]$`, '', ['\x10', '\x19', '\x1f', '0', '_', '\\']);
    record(R`^[\c0-\c_]$`, '', ['\x0f', '\x10', '\x1a', '\x1f', ' ']);
    record(R`^[^\c9-\c_]$`, '', ['\x18', '\x19', '\x1f', 'x']);
    record(R`^[\c]$`, '', ['\\', 'c', ']', 'C']);
    record(R`^[\c-z]$`, 'i', ['\\', 'C', 'K', 'K', 'ſ', '-', 'b']);
    record(R`^[\cA-z]$`, 'i', ['\x00', '\x01', 'K', 'K', 'ſ']);
    record(R`^[\cA\c0a-z\s]$`, 'i', ['\x01', '\x10', 'K', 'K', 'ſ', '\u00a0']);
    record(R`^(?i:[^\c_a-z])(?-i:[\c_a-z])$`, '', ['Ka', 'ſa', 'KA', 'K\x1f', 'Ka']);
    record(R`^[\cAa-z\s]$`, 'iu', ['\x01', 'K', 'K', 'ſ']);
    record(R`^[\c\w]$`, 'i', ['\\', 'C', 'S', 'ſ', '_']);
    record(R`(\c[7])`, 'y', ['🧪!\\c7', '🧪!\\cc7', '🧪!c7'],
        {pos: 2, consume: false, lastIndex: 1});
    record(R`[\c0]+`, 'g', ['?a\x10\x10b\x10', '?0'], {pos: 1, lastIndex: 99});

    for (const [source, flags] of [
        [R`\c`, 'u'], [R`\c0`, 'u'], [R`\c_`, 'v'],
        [R`[\c]`, 'u'], [R`[\c0]`, 'u'], [R`[\c_]`, 'v'],
        [R`[a-\c]`, ''], [R`[\c_-\c0]`, ''],
    ]) {
        assert.throws(() => new RegExp(source, flags), SyntaxError);
        console.log(JSON.stringify({source, flags, invalid: true}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
