// Capture with capture_browser_fixture.mjs and the @codemirror/state pin.
import {Text} from '@codemirror/state';

const encoder = new TextEncoder();
const cases = [
    ['suffix-lands-at-upper-bound', ['ab', 'cd'], '\n', 3, [1, 9, 0, 0]],
    ['rewind-lands-at-upper-bound', ['abcd', 'ef'], '\n', 4, [-1, 1, 0, 0]],
    ['unicode-crlf-upper-bound', ['α', '💡'], '\r\n', 2, [1, 3, 0, 0]],
    ['skip-below-upper-bound', ['abcd', 'ef'], '\n', 7, [1, 1, 0, 0]],
    ['zero-skip-at-upper-bound', ['ab', 'cd'], '\n', 3, [1, 0, 0, 0]],
];

globalThis.nativeSupport = cases.map(([id, lines, separator, upper, skips]) => {
    const doc = Text.of(lines);
    const from = encoder.encode(doc.sliceString(0, upper, separator)).length;
    const cursor = doc.iterRange(upper, 0);
    const steps = skips.map(skip => {
        const {value, done, lineBreak} = cursor.next(skip);
        return [skip, lineBreak ? separator : value, done, lineBreak];
    });
    return JSON.stringify({id, source: lines.join(separator), upper, from, steps});
});
