// Capture with capture_browser_fixture.mjs and @codemirror/streamparser.
import {StringStream} from '@codemirror/streamparser';

const R = String.raw;
const cases = [
    [R`^([\k])$`, 'di', 'K'],
    [R`^([\k])$`, 'di', 'K'],
    [R`^([\I])$`, 'di', 'ı'],
    [R`^([\I])$`, 'di', 'i'],
    [R`^([\S\k])$`, 'di', '\t'],
    [R`^([^\K\B])$`, 'di', 'K'],
    [R`^([^\K\B])$`, 'di', 'b'],
    [R`^([\j-\l]+)$`, 'di', 'JKl'],
    [R`^([\j-\l]+)$`, 'di', 'K'],
    [R`^([\l-\j])$`, 'di', ''],
    [R`^([\u-\x\k]+)$`, 'di', 'UVWwXK'],
    [R`^([\u-\x\k]+)$`, 'di', 'K'],
    [R`^([k\xZ\u4Q]+)$`, 'di', 'KxzU4q'],
    [R`^([k\xZ\u4Q]+)$`, 'di', 'K'],
    [R`^([\w-\k]+)$`, 'di', 'K-9'],
    [R`^([\w-\k]+)$`, 'di', 'K'],
    [R`^(?i:([\K]))([\k])$`, 'd', 'kK'],
    [R`^(?i:([\K]))([\k])$`, 'd', 'kk'],
    [R`^(?i:([\K]))([\k])$`, 'd', 'Kk'],
    [R`^(?-i:([\K]))([\k])$`, 'di', 'KK'],
    [R`^(?-i:([\K]))([\k])$`, 'di', 'kK'],
    [R`([\k]+)`, 'diy', '🦀KKK!', 2, 1],
    [R`([\k]+)`, 'diy', '🦀KKK!', 2, 0, false],
    [R`([\k]+)`, 'dig', '🦀KKKkk!', 2, 9],
    [R`^(?<id>k)([\K])$`, 'di', 'kK'],
    [R`^(?<id>k)([\k])$`, 'di', 'kk'],
    [R`^([\K])$`, 'diu', 'K'],
    [R`^([\K])$`, 'div', 'K'],
    [R`^([\u-\x])$`, 'diu', 'x'],
    [R`^([\u-\x])$`, 'div', 'x'],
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
