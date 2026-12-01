// Capture with capture_browser_fixture.mjs and the @codemirror/state pin.
import {Text} from '@codemirror/state';

const encoder = new TextEncoder();
const cases = [
    ['cross-upper', ['abcd', '', 'fgh', 'ij'], '\n', 5, 0, [[0, 0], [-2, -2], [0, 0], [0, 0], [0, 0]]],
    ['cap-at-lower-distance', ['zero', 'one', 'two', 'tail'], '\n', 12, 7, [[0, 0], [-9, -9], [0, 0], [0, 0], [0, 0]]],
    ['within-cap', ['zero', 'one', 'two', 'tail'], '\n', 12, 7, [[0, 0], [-1, -1], [0, 0], [0, 0], [-1, -1]]],
    ['cross-upper-utf8-crlf', ['éab', '', '𐐀z', 'tail'], '\r\n', 4, 0, [[0, 0], [-2, -4], [0, 0], [0, 0], [0, 0]]],
];

globalThis.nativeSupport = cases.map(([id, lines, separator, upper, lower, skips]) => {
    const doc = Text.of(lines);
    const byteOffset = offset => encoder.encode(doc.sliceString(0, offset, separator)).length;
    const cursor = doc.iterRange(upper, lower);
    const steps = skips.map(([units, bytes]) => {
        const {value, done, lineBreak} = cursor.next(units);
        return [bytes, lineBreak ? separator : value, done, lineBreak];
    });
    return JSON.stringify({id, source: lines.join(separator), from: byteOffset(upper), to: byteOffset(lower), steps});
});
