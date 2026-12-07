// Run from the repository root with Node 26.11.1. The production crate does not run JS.
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {readFileSync, writeFileSync} from 'node:fs';

assert.equal(process.versions.node, '26.11.1');
assert.equal(process.versions.v8, '14.6.202.34-node.37');
assert.equal(process.versions.icu, '78.3');
assert.equal(process.versions.unicode, '17.0');
function lines(file, digest) {
    const data = readFileSync(`target/cm-reference/archives/unicode-17.0.0/${file}.txt`);
    assert.equal(createHash('sha256').update(data).digest('hex'), digest);
    return data.toString().split(/\r?\n/).map(l => l.split('#')[0].trim()).filter(Boolean).map(l => l.split(';').map(x => x.trim()));
}
const out = file => `crates/stream-parser/src/stream_parser/utf16/unicode/${file}.txt`;
// Split at DC00 so that DBFF and DC00 do not form an unintended pair.
const chunks = [[0, 0xdc00], [0xdc00, 0x10000], [0x10000, 0x110000]].map(([a,b]) => {
    let text = '';
    for (let cp = a; cp < b; cp++) text += String.fromCodePoint(cp);
    return [a, text, a === 0x10000 ? 2 : 1];
});
const properties = [];
function record(names) {
    names = [...new Set(names)].filter(name => { try {new RegExp(`\\p{${name}}`, 'v'); return true;} catch {return false;} });
    if (!names.length) return;
    const re = new RegExp(`\\p{${names[0]}}+`, 'gv'), bounds = [];
    for (const [base, text, width] of chunks) {
        for (const m of text.matchAll(re)) {
            const start = base + m.index / width, end = start + m[0].length / width;
            if (start === bounds.at(-1)) bounds.pop(); else bounds.push(start);
            bounds.push(end);
        }
    }
    properties.push(`${names.join(' ')};${bounds.map(x => x.toString(16)).join(' ')}`);
}
for (const names of lines('PropertyAliases', '4441f573caf952ffece1d7c892e7715bd7136dfc26f96eb6f268bf1e474715fb')) record(names);
for (const [prop, ...values] of lines('PropertyValueAliases','64e9a5f76f7a1e8b5a47d6a1f9a26522a251208f5276bdfa1559dac7cf2e827a')) {
    const keys = prop === 'gc' ? [['', 'gc=', 'General_Category=']] : prop === 'sc' ? [['sc=', 'Script='], ['scx=', 'Script_Extensions=']] : [];
    for (const group of keys) record(group.flatMap(p => values.map(v => p+v)));
}
for (const name of ['Any','ASCII','Assigned']) record([name]);
writeFileSync(out('properties'), properties.join('\n') + '\n');
const sequences = [ ...lines('emoji-sequences', '12cc8267dc33cbd11ed32bcf6fc5dc2ad9c7a77bae1bdfba2f41b1b9b3ead8dd'), ...lines('emoji-zwj-sequences', '5b25441daed2322b068c5e70cda522946a4f0274df864445a1965a92e5fc5cad') ];
writeFileSync(out('emoji'), sequences.map(([seq,prop]) => `${prop};${seq}`).join('\n') + '\n');
const folds = lines('CaseFolding','ff8d8fefbf123574205085d6714c36149eb946d717a0c585c27f0f4ef58c4183');
writeFileSync(out('full_fold'), folds.filter(([, status])=>status==='F').map(([cp,,dst])=>`${cp};${dst}`).join('\n')+'\n');
const lower = [];
for (let cp = 0; cp <= 0x10ffff; cp++) {
    const str = String.fromCodePoint(cp), lc = str.toLowerCase();
    if (lc !== str) lower.push(cp.toString(16) + ';' + Array.from(lc, c => c.codePointAt(0).toString(16)).join(' '));
}
writeFileSync(out('lowercase'), lower.join('\n') + '\n');
