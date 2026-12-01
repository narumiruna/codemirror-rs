// Capture with capture_browser_fixture.mjs and @codemirror/streamparser.
import {StringStream} from '@codemirror/streamparser';

const R = String.raw;
const cases = [
    [R`^([k\/])$`, 'i', 'K'],
    [R`^([k\/])$`, 'i', 'K'],
    [R`^([k\/])$`, 'i', '/'],
    [R`^([k\/])$`, 'i', '!'],
    [R`^[^k\!]$`, 'i', 'K'],
    [R`^[^k\!]$`, 'i', 'K'],
    [R`^[^k\!]$`, 'i', '!'],
    [R`^[s\(-\*]$`, 'i', 'ſ'],
    [R`^[s\(-\*]$`, 'i', ')'],
    [R`^[s\(-\*]$`, 'i', '+'],
    [R`^((?i:[k\/]))(?-i:[k\/])$`, '', 'Kk'],
    [R`^((?i:[k\/]))(?-i:[k\/])$`, '', 'KK'],
    [R`^((?i:[k\/]))(?-i:[k\/])$`, '', 'Kk'],
    [R`^[k\/]$`, '', 'K'],
    [R`^[k\/]$`, 'iu', 'K'],
    [R`^[k\/]$`, 'iv', 'K'],
    [R`([k\/]+)`, 'gi', '🦀KK/Kk', 2, 99],
    [R`([k\/]+)`, 'iy', '🦀KK/', 2, 0, false],
    [R`([k\/]+)`, 'iy', '🦀KK/', 2, 0],
];

globalThis.nativeSupport = cases.map(([source, flags, text, pos = 0, lastIndex = 0, consume = true]) => {
    const regex = new RegExp(source, flags);
    const stream = new StringStream(text, 4, 2);
    stream.start = stream.pos = pos;
    regex.lastIndex = lastIndex;
    const match = stream.match(regex, consume);
    const result = match && (regex.global ? match : [match.index, ...match]);
    return JSON.stringify({source, flags, text, pos, consume, lastIndex,
        result, end: stream.pos, lastAfter: regex.lastIndex, current: stream.current()});
});
