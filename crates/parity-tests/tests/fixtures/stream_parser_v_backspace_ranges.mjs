// Capture with capture_browser_fixture.mjs and @codemirror/streamparser.
import {StringStream} from '@codemirror/streamparser';

const R = String.raw;
const cases = [
    [R`^([\b-\n]+)$`, 'dv', '\b\t\n'],
    [R`^([\b-\n]+)$`, 'dv', '\u0007'],
    [R`^([\b-\n]+)$`, 'dv', 'b'],
    [R`^([\x06-\b]+)$`, 'du', '\u0006\u0007\b'],
    [R`^([\x06-\b]+)$`, 'dv', '\u0006\u0007\b'],
    [R`^([\x06-\b]+)$`, 'dv', '\t'],
    [R`^([^\b-\n])$`, 'dv', '\t'],
    [R`^([^\b-\n])$`, 'dv', 'b'],
    [R`^([[\b-\x0c]&&[\x09-\x0d]]+)$`, 'div', '\t\n'],
    [R`^([[\b-\x0c]&&[\x09-\x0d]]+)$`, 'div', '\b'],
    [R`^([\q{\b\]|x}])$`, 'dv', '\b]'],
    [R`^(\b[\[\\]?)`, 'dv', 'word'],
    [R`(\b\w+)`, 'dv', '🦀word', 2, 0, false],
    [R`([\b-\n]+)`, 'dvy', '🦀\t\n!', 2],
    [R`([\b-\n]+)`, 'dvy', '🦀\t\n!', 2, 1, false],
    [R`[\n-\b]`, 'dv', ''],
    [R`[\b-\x07]`, 'dv', ''],
    [R`[\b-\d]`, 'dv', ''],
    [R`\b+`, 'dv', ''],
];

const units = text => Array.from({length: text.length}, (_, index) => text.charCodeAt(index));
globalThis.nativeSupport = cases.map(([source, flags, text, pos = 0, lastIndex = 0, consume = true]) => {
    const input = {source, flags, text, pos, lastIndex, consume};
    let regex;
    try {
        regex = new RegExp(source, flags);
    } catch (error) {
        if (!(error instanceof SyntaxError)) throw error;
        return JSON.stringify({...input, invalid: true});
    }
    const stream = new StringStream(text, 4, 2);
    stream.start = stream.pos = pos;
    regex.lastIndex = lastIndex;
    const match = stream.match(regex, consume);
    const result = match && {captures: match.map(units), indices: [...match.indices]};
    return JSON.stringify({...input, result, end: stream.pos, lastAfter: regex.lastIndex, current: units(stream.current())});
});
