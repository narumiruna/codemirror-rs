// node --stack-size=4096 python_context_packing.mjs <offline-archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the offline npm archives');
const root = mkdtempSync(join(tmpdir(), 'python-context-pack-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    const {pythonLanguage} = await load('@codemirror/lang-python');
    const parser = pythonLanguage.parser.configure({strict: true});
    const cases = [
        ['small bracket, format and function contexts', 0, 0, '',
            'class Demo:\n    def foo(a=[(0,)]):\n        # comment\n        return f"😀{a[0]}"\n'],
        ['deep unary before a wide number', 2522, 1021, 'a = ', '\nnext = 0\n'],
        ['deep unary within a suite', 2600, 1021, 'def foo():\n    a = ',
            '\n    s = f"{a}😀"\n    return a\nx = 0\n'],
        ['deep unary following an f-string', 2539, 1022, 's = f"{foo}😀"\ndef bar():\n    a = ',
            '\n    return a\n'],
    ];
    for (const [name, depth, fill, prefix, suffix] of cases) {
        const source = prefix + '-'.repeat(depth) + '9'.repeat(fill) + suffix;
        const tree = parser.parse(source);
        assert.equal(tree.length, source.length);
        const rows = [];
        let level = 0;
        tree.iterate({enter(node) {
            assert(!node.type.isError);
            rows.push([level++, node.type.id, node.name, node.from, node.to, node.tree === null]);
        }, leave() { level--; }});
        let hash = 0xcbf29ce484222325n;
        for (const byte of Buffer.from(JSON.stringify(rows))) {
            hash = BigInt.asUintN(64, (hash ^ BigInt(byte)) * 0x100000001b3n);
        }
        const packed = rows.filter(row => row[5]).length;
        console.log(JSON.stringify({name, depth, fill, prefix, suffix, nodes: rows.length,
            packed, hash: hash.toString(16).padStart(16, '0')}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
