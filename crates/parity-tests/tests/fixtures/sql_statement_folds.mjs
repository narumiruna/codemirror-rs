// Capture with capture_browser_fixture.mjs and @codemirror/lang-sql.
import {foldable} from '@codemirror/language';
import * as sql from '@codemirror/lang-sql';
import {EditorState, Text} from '@codemirror/state';

const encoder = new TextEncoder();
function originalOffsets(source) {
    const offsets = [0];
    let byte = 0;
    for (const [part] of source.matchAll(/\r\n|[^]/gu)) {
        if (part.length === 2 && part !== '\r\n') offsets.push(null);
        offsets.push(byte += encoder.encode(part).length);
    }
    return pos => {
        const at = offsets[pos];
        if (!Number.isInteger(at)) throw new Error(`Not an original byte boundary: ${pos}`);
        return at;
    };
}

const cases = [
    ['lone-cr', 'StandardSQL', 'SELECT 1\rFROM users;'],
    ['lf', 'StandardSQL', 'SELECT 1\nFROM users;'],
    ['crlf', 'StandardSQL', 'SELECT 1\r\nFROM users;'],
    ['later-statement', 'PostgreSQL', "SELECT 0;\r  SELECT '🧪'\rFROM users;\rSELECT 3;"],
    ['mixed-terminators', 'MySQL', 'SELECT `表`\r\nFROM `users`;\rSELECT 2\rFROM `orders`;\nSELECT 3;'],
    ['utf16-cutoff', 'PostgreSQL', `SELECT '${'a'.repeat(89)}🧪bc'\rFROM users;`],
    ['block-comment', 'Cassandra', '/* note\rcontinued\r*/\rSELECT 1;'],
    ['explicit LF keeps lone CR', 'StandardSQL', 'SELECT 1\rFROM users\nWHERE active;', '\n'],
    ['explicit custom separator keeps lone CR', 'StandardSQL', 'SELECT 1\rFROM users\r\nWHERE active;', '||'],
];

globalThis.nativeSupport = cases.map(([id, dialect, source, separator]) => {
    const state = EditorState.create({
        doc: separator === undefined ? source : Text.of(source.split(/\r?\n/)),
        extensions: [sql.sql({dialect: sql[dialect]}),
            separator === undefined ? [] : EditorState.lineSeparator.of(separator)],
    });
    const byteAt = originalOffsets(source);
    const lines = [];
    for (let number = 1; number <= state.doc.lines; number++) {
        const {from, to} = state.doc.line(number);
        const fold = foldable(state, from, to);
        lines.push([byteAt(from), byteAt(to), fold && [byteAt(fold.from), byteAt(fold.to)]]);
    }
    return JSON.stringify({id, dialect, source, separator, lines});
});
