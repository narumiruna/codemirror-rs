// Run with Node and a directory of SHA-512-pinned npm archives.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'usage: node lezer_explicit_lf.mjs <archive directory>');
const scratch = mkdtempSync(join(tmpdir(), 'lezer-explicit-lf.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {lezerLanguage} = await load('@codemirror/lang-lezer');
    const {Compartment, EditorState} = await load('@codemirror/state');
    const {syntaxTree} = await load('@codemirror/language');
    const {highlightTree, tags} = await load('@lezer/highlight');
    Date.now = () => 0; // Do not let a wall-clock parse budget affect the tiny fixtures.

    function snapshot(parse, byte) {
        try {
            const tree = parse();
            const nodes = [], comments = [];
            tree.iterate({enter: node => { nodes.push([node.name, byte(node.from), byte(node.to)]); }});
            highlightTree(tree, {style: ts => ts.includes(tags.lineComment) ? 'comment' : null},
                (from, to) => comments.push([byte(from), byte(to)]));
            return {nodes, comments};
        } catch (error) {
            const match = /^No parse at (\d+)$/.exec(error.message);
            if (!match) throw error;
            return {offset: byte(Number(match[1]))};
        }
    }

    for (const source of ['//x\r\nR {}', '//é😀\r\nR {}', 'R { "a\\\r\nb" }']) {
        for (const separator of [null, '\n', '\r\n']) {
            const normalized = separator === '\n' ? source : source.replaceAll('\r\n', '\n');
            const cr = source.indexOf('\r');
            const rawByte = at => Buffer.byteLength(source.slice(0, at + Number(source !== normalized && at > cr)));
            const storedByte = at => Buffer.byteLength(normalized.slice(0, at));
            for (const strict of [false, true]) {
                const language = lezerLanguage.configure({strict});
                const state = () => EditorState.create({
                    doc: source,
                    extensions: [language, separator === null ? [] : EditorState.lineSeparator.of(separator)],
                });
                const parse = () => {
                    const editor = state();
                    assert.equal(editor.doc.toString(), normalized);
                    return syntaxTree(editor);
                };
                console.log(JSON.stringify({
                    source, separator, strict, storedSource: normalized,
                    raw: snapshot(parse, rawByte), stored: snapshot(parse, storedByte),
                }));
            }
        }
    }

    const source = 'R { "a" }', insert = '\\\r\nb', from = 6;
    const slot = new Compartment();
    const strict = lezerLanguage.configure({strict: true});
    const separator = EditorState.lineSeparator.of('\n');
    for (const reconfigure of [false, true]) {
        const state = EditorState.create({doc: source, extensions: [separator, slot.of(reconfigure ? lezerLanguage : strict)]});
        const result = snapshot(() => syntaxTree(state.update({
            changes: {from, insert},
            effects: reconfigure ? slot.reconfigure(strict) : [],
        }).state), at => at);
        console.log(JSON.stringify({source, insert, from, reconfigure, result}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
