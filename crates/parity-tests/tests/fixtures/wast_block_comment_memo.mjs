// node wast_block_comment_memo.mjs <local-archive-root> > wast_block_comment_memo.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'wast-block-comment-memo-'));

function rows(tree) {
    const result = [];
    let depth = 0;
    tree.iterate({
        enter(node) { result.push([depth++, node.type.id, node.from, node.to]); },
        leave() { depth--; },
    });
    return result;
}

function summary(rows) {
    let hash = 0xcbf29ce484222325n;
    for (const byte of Buffer.from(JSON.stringify(rows))) {
        hash = BigInt.asUintN(64, (hash ^ BigInt(byte)) * 0x100000001b3n);
    }
    return {nodes: rows.length, errors: rows.filter(row => row[1] === 0).length,
        hash: hash.toString(16).padStart(16, '0')};
}

try {
    const {pins, load} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    assert.equal(pins.get('@codemirror/lang-wast').version, '6.0.2');
    const {wastLanguage} = await load('@codemirror/lang-wast');
    const {ensureSyntaxTree} = await load('@codemirror/language');
    const {EditorState} = await load('@codemirror/state');
    // Each input has this many openers, then these exact units, then more openers and a suffix.
    for (const [name, prefix, middle, rest, suffix] of [
        ['unterminated', 512, [], 0, ''],
        ['supplementary and ffff', 256, [0xd83d, 0xde00, 0xffff], 256, ''],
        ['unpaired high and low', 256, [0xd800, 0xffff, 0xdc00], 256, ''],
        ['unpaired low before a real comment', 64, [0xdc00], 64, ';) (i32)'],
        ['real closer', 512, [], 0, ';) (i32)'],
        ['overlapping closer', 512, [], 0, ';;) (i32)'],
        ['adjacent opener and closer', 511, [], 0, '(;) (i32)'],
        ['semicolon cannot close its own opener', 0, [], 0, '(;)'],
        ['ffff before a real closer', 64, [0xffff], 0, ';)'],
    ]) {
        const source = '(;'.repeat(prefix) + String.fromCharCode(...middle) + '(;'.repeat(rest) + suffix;
        const raw = rows(wastLanguage.parser.parse(source));
        const editor = EditorState.create({doc: source, extensions: wastLanguage.extension});
        assert.deepEqual(rows(ensureSyntaxTree(editor, editor.doc.length, 2000)), raw, name);
        console.log(JSON.stringify({name, prefix, middle, rest, suffix, ...summary(raw)}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
