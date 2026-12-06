// node crates/parity-tests/tests/fixtures/python_nested_context.mjs <offline-archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the offline npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'python-nested-context-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {pythonLanguage} = await load('@codemirror/lang-python');
    const parser = pythonLanguage.parser.configure({strict: true});
    const values = [
        ['parens control', 255, 'a = ', '(', '"😀"', ')', '\nafter = 1\n'],
        ['parens', 301, 'a = ', '(', '"😀"', ')', '\nafter = 1\n'],
        ['mixed brackets', 317, 'a = ', '[(', '"\udc00😀"', ')]', '\nafter = 1\n'],
        ['f-string', 382, 'a = f"🦀{', '(', 'c', ')', '}"\nafter = 1\n'],
        ['indentation', 268, '', '', 'print("😀")', '', '\nafter = 1\n'],
    ];
    for (const [name, depth, head, open, atom, close, tail] of values) {
        const leading = name === 'indentation' ?
            Array.from({length: depth}, (_, level) => ' '.repeat(level) + 'if True:\n').join('') + ' '.repeat(depth) : head;
        const doc = leading + open.repeat(depth) + atom + close.repeat(depth) + tail;
        const complete = parser.parse(doc);
        const unit = layout(complete);
        assert.equal(complete.length, doc.length);
        let recovery = null;
        if (close) {
            const at = doc.indexOf(tail) - 1;
            const bad = doc.slice(0, at) + doc.slice(at + 1);
            try {
                parser.parse(bad);
                assert.fail('expected strict failure');
            } catch (error) {
                const match = /^No parse at (\d+)$/.exec(error.message);
                assert(match, error.message);
                recovery = {at, offset: Number(match[1])};
            }
        }
        console.log(JSON.stringify({name, depth, head, open, atom: atom.split('').map(ch => ch.charCodeAt(0)), close, tail, unit, recovery}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}

function layout(tree) {
    const rows = [];
    let level = 0, maxDepth = 0;
    tree.iterate({enter(node) {
        assert(!node.type.isError);
        maxDepth = Math.max(maxDepth, level);
        rows.push([level++, node.type.id, node.name, node.from, node.to]);
    }, leave() { level--; }});
    let hash = 0xcbf29ce484222325n;
    for (const byte of Buffer.from(JSON.stringify(rows))) {
        hash = BigInt.asUintN(64, (hash ^ BigInt(byte)) * 0x100000001b3n);
    }
    return {maxDepth, nodes: rows.length, hash: hash.toString(16).padStart(16, '0')};
}
