// From the repository root:
// node crates/merge/tests/fixtures/merge_chunk_text_lines.mjs <archive-dir> > crates/merge/tests/fixtures/merge_chunk_text_lines.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const cases = [
    ['content LF before a change at EOF', ['head 🐈\n[old]'], ['head 🐈\n[new]'],
        [['A', '[old]', '[one]'], ['B', '[new]', '[two]']]],
    ['same bytes with a raw LF', 'head 🐈\n[old]', 'head 🐈\n[new]',
        [['A', '[old]', '[one]'], ['B', '[new]', '[two]']]],
    ['raw CRLF', 'head 🐈\r\n[old]', 'head 🐈\r\n[new]',
        [['A', '[old]', '[one]'], ['B', '[new]', '[two]']]],
    ['content CRLF plus punctuation', ['X+\r\nY'], ['A+\r\nB'],
        [['A', 'Y', 'Z'], ['B', 'B', 'D']]],
    ['same bytes with a raw CRLF separator', 'X+\r\nY', 'A+\r\nB',
        [['A', 'Y', 'Z'], ['B', 'B', 'D']]],
    ['same bytes with content CR before a stored LF', ['X+\r', 'Y'], ['A+\r', 'B'],
        [['A', 'Y', 'Z'], ['B', 'B', 'D']]],
    ['content CRLF before a stored LF', ['X+\r\nY', 'tail'], ['A+\r\nB', 'tail']],
    ['content CRLF makes an insertion longer than three units',
        ['lead é🍏', 'abcdef', 'tail'], ['lead é🍏', 'abc\r\nxydef', 'tail'],
        [['A', 'c', 'c\r\nzz'], ['B', '\r\nxy', '']]],
    ['content LF after a change before a recorded break', ['[old]\nkeep', 'tail'], ['[new]\nkeep', 'tail']],
    ['two edits on one recorded line', ['X!\nkeep\nlast!Y', 'tail'], ['A!\nkeep\nlast!B', 'tail']],
    ['deletion starts at a shared content LF', ['\n!!\ntail'], ['\ntail']],
    ['content LF at EOF versus a terminal empty line', ['head!\n'], ['head!', '']],
    ['explicit empty final line opposite content at EOF', ['head 🐈\n[old]', ''], ['head 🐈\n[new]']],
    ['update margin inside a recorded line',
        ['left A', 'keep', `note\n${'.'.repeat(1050)}[old]`],
        ['left B', 'keep', `note\n${'.'.repeat(1050)}[old]`],
        [['B', '[old]', '[new]'], ['A', '[old]', '[one]']]],
    ['content CRLF in a rediff after a retained chunk',
        ['left A', 'keep', `${'.'.repeat(1050)}X+\r\nY`],
        ['left B', 'keep', `${'.'.repeat(1050)}X+\r\nY`],
        [['B', 'X+\r\nY', 'A+\r\nB'], ['A', 'Y', 'Z']]],
];

function offsets(source, collapseCRLF = false) {
    const map = new Map([[0, 0]]);
    let units = 0, bytes = 0;
    for (const part of source.match(collapseCRLF ? /\r\n|[\s\S]/gu : /[\s\S]/gu) ?? []) {
        units += collapseCRLF && part === '\r\n' ? 1 : part.length;
        map.set(units, bytes += Buffer.byteLength(part));
    }
    return position => {
        assert(map.has(position), `not a scalar boundary: ${position}`);
        return map.get(position);
    };
}

const scratch = mkdtempSync(join(tmpdir(), 'codemirror-merge-text-lines.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {Chunk, diff, presentableDiff} = await load('@codemirror/merge');
    const {ChangeSet, Text} = await load('@codemirror/state');
    const config = {scanLimit: 500};
    for (const [name, a, b, edits = []] of cases) {
        const input = [a, b];
        const raw = input.map(source => Array.isArray(source) ? source.join('\n') : source);
        const explicit = input.map(Array.isArray);
        const docs = input.map(source => Text.of(Array.isArray(source) ? source : source.split(/\r\n|\n/)));
        const steps = [];
        let chunks;
        for (const edit of [null, ...edits]) {
            if (edit) {
                const [side, needle, insert] = edit;
                const i = side === 'A' ? 0 : 1;
                const doc = docs[i].toString();
                const from = doc.indexOf(needle);
                assert(from >= 0 && from === doc.lastIndexOf(needle));
                const changes = ChangeSet.of({from, to: from + needle.length, insert: Text.of([insert])}, doc.length);
                docs[i] = changes.apply(docs[i]);
                raw[i] = raw[i].replace(needle, () => insert);
                chunks = Chunk[`update${side}`](chunks, ...docs, changes.desc, config);
            } else {
                chunks = Chunk.build(...docs, config);
            }
            const [A, B] = raw.map(text => offsets(text));
            const [logicalA, logicalB] = raw.map((text, i) => offsets(text, !explicit[i]));
            const spans = (changes, atA, atB, offsetA = 0, offsetB = 0) => changes.map(c => [
                atA(offsetA + c.fromA), atA(offsetA + c.toA), atB(offsetB + c.fromB), atB(offsetB + c.toB),
            ]);
            steps.push({
                edit,
                raw: spans(diff(...raw, config), A, B),
                display: spans(presentableDiff(...raw, config), A, B),
                chunks: chunks.map(c => ({
                    range: [
                        logicalA(c.fromA), logicalA(Math.min(c.toA, docs[0].length)),
                        logicalB(c.fromB), logicalB(Math.min(c.toB, docs[1].length)),
                    ],
                    changes: spans(c.changes, logicalA, logicalB, c.fromA, c.fromB),
                    precise: c.precise,
                })),
                // Record the sentinel separately: native chunk bounds stop at the real EOF.
                virtualEnds: chunks.map(c => [c.toA > docs[0].length, c.toB > docs[1].length]),
            });
        }
        console.log(JSON.stringify({name, a, b, steps}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
