// node crates/state/tests/fixtures/utf16_text_lines.mjs <archive-root>
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-utf16-lines.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {Text} = await load('@codemirror/state');
    const H = 0xd83d, L = 0xde00, CR = 13, LF = 10;
    const units = str => Array.from({length: str.length}, (_, i) => str.charCodeAt(i));
    for (const [name, recipe, probes] of [
        ['empty', [[0, []]], [0]],
        ['stored breaks beside surrogate halves and content CRLF',
            [[0, []], [0, [H, L, CR, LF]], [0, [H]], [0, [L, LF]], [0, []]],
            [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]],
        ['leaf seam is not a line break',
            [[1023, [H, L, CR]], [0, []], [0, [LF, H]], [0, []]],
            [0, 1022, 1023, 1024, 1025, 1026, 1027, 1028, 1029, 1030, 1031]],
    ]) {
        const doc = Text.of(recipe.map(([a, rest]) => 'a'.repeat(a) + String.fromCharCode(...rest)));
        const bounds = line => [line.number, line.from, line.to];
        const lines = Array.from({length: doc.lines}, (_, i) => doc.line(i + 1));
        console.log(JSON.stringify({name, recipe, lines: lines.map(line => [...bounds(line), units(line.text)]),
            probes: probes.map(at => [at, bounds(doc.lineAt(at))])}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
