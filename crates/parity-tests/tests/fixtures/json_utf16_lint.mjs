// node json_utf16_lint.mjs <archive-root> > json_utf16_lint.jsonl
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(realpathSync(tmpdir()), 'codemirror-json-utf16-lint.'));
const toUnits = str => Array.from({length: str.length}, (_, i) => str.charCodeAt(i));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState, Text} = await load('@codemirror/state');
    const {jsonParseLinter} = await load('@codemirror/lang-json');
    const lint = jsonParseLinter();
    for (const [name, lines] of [
        ['empty', ['']],
        ['literal lead and trail surrogates', ['["\ud800", "\udc00"]']],
        ['escaped surrogate', ['"\\ud800"']],
        ['reversed surrogate units', ['"\udc00\ud800"']],
        ['bad lead surrogate value', ['[\ud800]']],
        ['bad trail surrogate value', ['[\udc00]']],
        ['bad supplementary scalar value', ['[😀]']],
        ['bad low surrogate escape', ['"\\\udc00"']],
        ['bad Unicode escape at lead unit', ['"\\u12😀"']],
        ['invalid escaped Latin-1 scalar', ['"\\ÿ"']],
        ['unlocated undefined', ['undefined']],
        ['unexpected number after literal prefix', ['[fa1se]']],
        ['literal LF and CRLF retain original units', ['["\udc00"\r\n', '2]']],
        ['literal LF inside a string', ['["\ud800\n"]']],
        ['literal CR inside a string across stored breaks', ['[', '"\ud800\r"]']],
        ['excerpt ends inside a pair', ['xaaaaaaaa😀bbbbbbbbbbb']],
        ['excerpt begins inside a pair', ['["😀",       xxxxxxxxxxxxxxxxxxxx]']],
        ['excerpt preserves an isolated lead unit', ['xaaaaaaaa\ud800bbbbbbbbbbb']],
        ['excerpt locates a position', ['  ?at position 5']],
        ['excerpt locates a byte boundary', ['?at position 2']],
        ['excerpt locates a position inside a pair', ['?at position 16😀']],
        ['excerpt chooses the first numeric position', ['?at position 0006']],
        ['excerpt clamps a large position', ['?at position 999999']],
        ['excerpt skips a nonnumeric position', ['?at position X']],
        ['excerpt locates a stored line', ['', '?at line 2 column 1']],
        ['excerpt line offsets keep embedded LF as content', ['\n', 'at line 2 column 1']],
        ['excerpt locates the previous unit when column is zero', ['', '?at line 2 column 0']],
        ['excerpt locates a negative offset', ['?at line 1 column 0']],
        ['excerpt invalid line', ['?at line 2 column 1']],
        ['excerpt line zero', ['?at line 0 column 1']],
        ['excerpt clamps a column', ['?at line 1 column 99']],
    ]) {
        const state = EditorState.create({doc: Text.of(lines)});
        let diagnostic = null, error = null;
        try {
            const [value] = lint({state});
            if (value) diagnostic = {...value, message: toUnits(value.message)};
        } catch (e) {
            if (!(e instanceof RangeError)) throw e;
            error = e.name;
        }
        console.log(JSON.stringify({name, lines: lines.map(toUnits), diagnostic, error}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
