// node crates/state/tests/fixtures/text_explicit_lines.mjs <archive-root>
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-text-explicit-lines.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {Text} = await load('@codemirror/state');
    function snapshot(doc) {
        const cursor = direction => {
            const values = [], cur = doc.iter(direction);
            for (cur.next(); !cur.done; cur.next()) values.push([cur.value, cur.lineBreak]);
            return values;
        };
        return {bytes: doc.toString(), lines: doc.toJSON(), joined: doc.sliceString(0, doc.length, '|'),
            forward: cursor(1), backward: cursor(-1),
            bounds: Array.from({length: doc.lines}, (_, i) => {
                const {from, to} = doc.line(i + 1);
                return [from, to];
            }),
        };
    }

    const lines = ['a\nb', 'c\r', 'd\r\ne', ''];
    const appended = ['', 'tail\nin', 'done'];
    const insert = ['x\n', 'y\r'];
    const doc = Text.of(lines);
    const slice = [1, doc.line(3).to - 1];
    const replace = [doc.line(2).from, doc.line(3).from + 1];
    const alternatives = [['a\nb', 'c'], ['a', 'b\nc']];
    console.log(JSON.stringify({lines, appended, insert, slice, replace, alternatives,
        base: snapshot(doc),
        sliced: snapshot(doc.slice(...slice)),
        appendedDoc: snapshot(doc.append(Text.of(appended))),
        replaced: snapshot(doc.replace(...replace, Text.of(insert))),
        alternativesEqual: Text.of(alternatives[0]).eq(Text.of(alternatives[1])),
    }));
} finally {
    rmSync(root, {recursive: true, force: true});
}
