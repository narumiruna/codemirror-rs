// Capture with capture_browser_fixture.mjs and @codemirror/streamparser.
import {StringStream} from '@codemirror/streamparser';

const R = String.raw;
const cases = [
    [R`^([\153])$`, 'di', 'K'],
    [R`^([\153])$`, 'di', 'K'],
    [R`^([\113])$`, 'di', 'k'],
    [R`^([\153])$`, 'd', 'K'],
    [R`^([^\153])$`, 'di', 'K'],
    [R`^([^\153])$`, 'di', 'k'],
    [R`^([\111\163]+)$`, 'di', 'iS'],
    [R`^([\111\163])$`, 'di', 'ı'],
    [R`^([\111\163])$`, 'di', 'ſ'],
    [R`^([\152-\154]+)$`, 'di', 'JKl'],
    [R`^([\152-\154]+)$`, 'di', 'K'],
    [R`^([\154-\152])$`, 'di', ''],
    [R`^([\0k]+)$`, 'di', '\0K'],
    [R`^([\0k]+)$`, 'di', 'K'],
    [R`^([\08k]+)$`, 'di', '\x008K'],
    [R`^([\08k]+)$`, 'di', 'K'],
    [R`^([\7\08\018\077k]+)$`, 'di', '\x07\x008\x018?K'],
    [R`^([\7\08\018\077k]+)$`, 'di', 'K'],
    [R`^([\770\1534]+)$`, 'di', '?0K4'],
    [R`^([\770\1534]+)$`, 'di', 'K'],
    [R`^([\8\9k]+)$`, 'di', '98K'],
    [R`^([\8\9k]+)$`, 'di', 'K'],
    [R`^([\153-\s]+)$`, 'di', 'K-\t'],
    [R`^([\153-\s]+)$`, 'di', 'K'],
    [R`^(?i:([\153]))([\153])$`, 'd', 'Kk'],
    [R`^(?i:([\153]))([\153])$`, 'd', 'Kk'],
    [R`^(?-i:([\153]))([\153])$`, 'di', 'kK'],
    [R`^(?-i:([\153]))([\153])$`, 'di', 'kK'],
    [R`([\153]+)`, 'diy', '🦀KK!', 2, 0, false],
    [R`([\153]+)`, 'diy', '🦀KK!', 2],
    [R`([\153]+)`, 'diy', '🦀KK!', 2, 1],
    [R`^([\153])$`, 'diu', ''],
    [R`^([\153])$`, 'div', ''],
    [R`^([\8k])$`, 'diu', ''],
    [R`^([\0k]+)$`, 'diu', '\0K'],
    [R`^([\0k]+)$`, 'div', '\0K'],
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
