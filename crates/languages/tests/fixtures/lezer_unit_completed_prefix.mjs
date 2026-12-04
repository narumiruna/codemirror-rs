// node lezer_unit_completed_prefix.mjs <local npm archives>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'lezer-unit-prefix-pin-'));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
try {
    const {load, pins} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    assert.equal(pins.get('@codemirror/lang-lezer').version, '6.0.2');
    assert.equal(pins.get('@lezer/lezer').version, '1.1.3');
    const {lezerLanguage} = await load('@codemirror/lang-lezer');
    const {DocInput} = await load('@codemirror/language');
    const {Text} = await load('@codemirror/state');
    const item = 'Pad { "😀" | "\\\ud800" }\r';
    const tail = '@top Main { "old" }';
    const count = 450;
    const doc = Text.of([...Array(count).fill(item), tail]);
    const at = doc.length - tail.length + tail.indexOf('old');
    const insert = '🦀\\\udc00';
    const cut = item.length * 30;
    assert.equal(lezerLanguage.parser.parse(new DocInput(doc)).topNode.lastChild.name, 'RuleDeclaration');
    const completed = doc.replace(at, at + 3, Text.of([insert]));
    const last = lezerLanguage.parser.parse(new DocInput(completed)).topNode.lastChild;
    const early = doc.replace(0, 3, Text.of(['Alt']));
    const pending = [last], nodes = [];
    while (pending.length) {
        const node = pending.pop();
        nodes.push([node.name, node.from, node.to, units(completed.sliceString(node.from, node.to))]);
        for (let child = node.lastChild; child; child = child.prevSibling) pending.push(child);
    }
    console.log(JSON.stringify({item: units(item), tail: units(tail), count, cut, edit: [at, at + 3],
        insert: units(insert), length: completed.length, nodes, early: units(early.line(1).text)}));
} finally {
    rmSync(scratch, {recursive:true, force:true});
}
