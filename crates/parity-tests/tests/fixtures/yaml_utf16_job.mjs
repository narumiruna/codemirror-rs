// node yaml_utf16_job.mjs <local-archive-root> > yaml_utf16_job.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'yaml-utf16-job-'));
const units = source => source.split('').map(ch => ch.charCodeAt(0));

function snapshot(parser, input, stop) {
    try {
        const parse = parser.startParse(input);
        parse.stopAt(stop);
        let tree;
        while (!(tree = parse.advance())) {}
        const rows = [];
        let depth = 0;
        tree.iterate({
            enter(node) { rows.push([depth++, node.type.id, node.name, node.from, node.to]); },
            leave() { depth--; },
        });
        return {rows};
    } catch (error) {
        const match = /^No parse at (\d+)$/.exec(error.message);
        if (!(error instanceof SyntaxError) || !match) throw error;
        return {offset: Number(match[1])};
    }
}

try {
    const {pins, load} = pinnedModules(archives, scratch);
    // The loader verifies SHA-512. Require local archives to disable downloads.
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    assert.equal(pins.get('@lezer/yaml').version, '1.0.4');
    assert.equal(pins.get('@codemirror/lang-yaml').version, '6.1.3');
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    const {parser} = await load('@lezer/yaml');
    const {yamlLanguage} = await load('@codemirror/lang-yaml');
    const {EditorState, Text} = await load('@codemirror/state');
    const {DocInput} = await load('@codemirror/language');
    const state = lines => EditorState.create({doc: Text.of(lines), extensions: EditorState.lineSeparator.of('||')});
    const lines = ['# 😀\r\nouter:', '  - |+2', '    😀\uD800', '    \uDC00x', '  - [\uD800, 😀, \uDC00]', 'tail: old  '];
    const before = state(lines);
    const source = before.doc.toString();
    assert.equal(source, lines.join('\n'));
    assert.equal(before.sliceDoc(), lines.join('||'));
    const after = state([...lines.slice(0, -1), 'tail: [\uDC00, 🦀, \uD800]  ', '']);
    const stop = source.indexOf('😀', source.indexOf('|+2')) + 1;
    for (const strict of [false, true]) {
        // Follow the raw YAML contract: no packed buffer range wraparound.
        const raw = parser.configure({strict, bufferLength: 0});
        const configured = yamlLanguage.configure({strict, bufferLength: 0}).parser;
        const check = ({doc}, at) => {
            const expected = snapshot(raw, doc.toString(), at);
            assert.deepEqual(snapshot(configured, new DocInput(doc), at), expected);
            return expected;
        };
        for (const [name, editor, cutoffs] of [
            ['empty', state(['']), [0]],
            ['indentation and raw units', before, [0, source.indexOf('\r') + 1, stop,
                source.lastIndexOf('😀') + 1, source.indexOf('tail'), source.length]],
            ['invalid token after a pair and lone units', state(['outer:\r\n  - [\uDC00]', '  - [\uD800, 😀, @]']), null],
        ]) {
            const text = editor.doc.toString();
            const invalid = text.indexOf('@');
            const stages = (cutoffs ?? [invalid - 1, invalid, text.length]).map(at => [at, check(editor, at)]);
            console.log(JSON.stringify({name, strict, units: units(text), stages}));
        }
        // Return one UTF-16 unit per chunk so a prefetched line or buffer does
        // not hide which part of the tail the pinned tokenizer requested.
        let readTo = 0;
        const tracked = {length: source.length, lineChunks: false,
            chunk(from) { readTo = Math.max(readTo, from + 1); return source.slice(from, from + 1); },
            read(from, to) { readTo = Math.max(readTo, to); return source.slice(from, to); }};
        const prefix = check(before, stop);
        assert.deepEqual(snapshot(raw, tracked, stop), prefix);
        const tail = source.indexOf('old');
        assert(stop < readTo && readTo < tail);
        const append = state([...lines, '']);
        console.log(JSON.stringify({name: 'edit', strict, before: units(source), after: units(after.doc.toString()),
            stop, tail, readTo, prefix, appended: check(append, append.doc.length), complete: check(after, after.doc.length)}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
