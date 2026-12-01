// Capture with capture_browser_fixture.mjs and @codemirror/streamparser.
import {StringStream} from '@codemirror/streamparser';

const R = String.raw;
const cases = [
    [R`^([\P{Ll}])$`, 'div', 'A'],
    [R`^([\P{Ll}])$`, 'div', 'a'],
    [R`^([\P{Ll}])$`, 'div', 'K'],
    [R`^([\P{Ll}])$`, 'div', '🦀'],
    [R`^([\P{Ll}])$`, 'diu', 'A'],
    [R`^([\P{Ll}])$`, 'dv', 'A'],
    [R`^([^\P{Ll}])$`, 'div', 'A'],
    [R`^([^\P{Ll}])$`, 'div', 'a'],
    [R`^([^\P{Ll}])$`, 'div', 'K'],
    [R`^([^\P{Ll}])$`, 'div', '🦀'],
    [R`^([^\P{Ll}])$`, 'dv', 'A'],
    [R`^((?i:[\P{gc=Ll}]+))(?-i:[\P{Ll}])$`, 'dv', '7!A'],
    [R`^((?i:[\P{gc=Ll}]+))(?-i:[\P{Ll}])$`, 'dv', '7aA'],
    [R`^.(?<=([^\P{Ll}]))!`, 'div', 'A!'],
    [R`([\P{Ll}]+)`, 'divy', '🦀A42', 2, 1],
    [R`([^\P{Ll}]+)`, 'divy', '🦀AK42', 2, 0, false],
    [R`[^\P{Ll}]+`, 'divg', '!A42z🦀', 1, 9],
    [R`^[\P{RGI_Emoji}]$`, 'div', 'A'],
    [R`^[\P{Ll}-x]$`, 'div', 'A'],
];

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
    const result = match && (regex.global ? match : {captures: [...match], indices: [...match.indices]});
    return JSON.stringify({...input, result, end: stream.pos, lastAfter: regex.lastIndex, current: stream.current()});
});
