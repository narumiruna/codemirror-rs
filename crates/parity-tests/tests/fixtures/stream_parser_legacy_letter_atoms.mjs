// node stream_parser_legacy_letter_atoms.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of npm archives');
const root = mkdtempSync(join(tmpdir(), 'stream-parser-legacy-atoms.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    const {StringStream} = await load('@codemirror/streamparser');
    const R = String.raw;
    function group(source, flags, inputs, {pos = 0, consume = true, lastIndex = 0} = {}) {
        for (const text of inputs) {
            const pattern = new RegExp(source, flags);
            const stream = new StringStream(text, 4, 2);
            stream.pos = pos;
            pattern.lastIndex = lastIndex;
            const match = stream.match(pattern, consume);
            const result = match && (pattern.global ? match : [match.index, ...match]);
            console.log(JSON.stringify({source,flags,text,pos,consume,lastIndex,result,end:stream.pos,lastAfter:pattern.lastIndex}));
        }
    }
    group('^(k)(s)(i)$', 'di', ['KSI','kSi','Ksi','kſi','ksı']);
    group('^(K|ſ|ı)$', 'di', ['K','K','s','ſ','I','ı']);
    group(R`^([x-z])?(\x6b)(\u0053)(\111)$`, 'di', ['YKsi','ksI','Ksi','kſi','ksı']);
    group(R`^(\k\K\i\I)$`, 'di', ['KkIi','KkiI','kkıI']);
    group(R`^(?s:.)((?i:s{2,3}))(?-i:K)$`, 'd', ['\nSsK','\nSsSK','\nSſK','\nssk']);
    group(R`^(?i:(?-i:K)k)(S)$`, 'd', ['KKS','KKS','KkS','KKs']);
    group(R`^\cS(s)\s$`, 'di', ['\x13S\t','\x13ſ\t']);
    group(R`^([sk])(k)(\S)$`, 'di', ['SKſ','ſkz','sKz']);
    group(R`(k|s)`, 'diy', ['🦀KK','🦀ſs'], {pos:2,consume:false});
    group(R`(k|s)`, 'dgi', ['🦀KKſS','🦀Kſ'], {pos:2,lastIndex:15});
    group('^(k)(s)(i)$', 'diu', ['KſI','ksı','ksi']);
    group('^(k)(s)(i)$', 'div', ['KſI','ksı','ksi']);
    group('^(K|ſ|ı)$', 'd', ['K','K','s','ſ','I','ı']);
    group(R`^..(?<=\1(k))x$`, 'di', ['KKx', 'kKx', 'KKx', 'Ssx', 'kKx']);
    group(R`^..(?<=\1(s))x$`, 'di', ['SSx', 'sSx', 'ſSx', 'sſx']);
    group(R`^(z)..(?<!\2(s))x$`, 'di', ['zSSx', 'zſSx', 'zssx', 'zksx']);
    group(R`^..(?<=(?=\1(k))..)x$`, 'di', ['Kax', 'KKx', 'Kax', 'aKx']);
    group(R`^.(?<=\1(k)?)x$`, 'di', ['Kx', 'ax', 'Kx']);

    for (const source of ['^(i)$', R`^\u004B$`, R`^\x53$`, '^(ı)$', '^(ſ)$', '^(K)$']) {
        const flags = 'i', pattern = new RegExp(source, flags), units = [];
        for (let unit = 0; unit <= 0xffff; unit++) {
            const stream = new StringStream(String.fromCharCode(unit), 4, 2);
            if (stream.match(pattern, false)) units.push(unit);
        }
        console.log(JSON.stringify({source, flags, units}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
