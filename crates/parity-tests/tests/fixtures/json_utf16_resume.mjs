// node crates/parity-tests/tests/fixtures/json_utf16_resume.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'codemirror-json-unit-resume.'));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {DocInput} = await load('@codemirror/language');
    const {Text} = await load('@codemirror/state');
    function snapshot(lines, stop, strict) {
        const parser = strict ? jsonLanguage.parser.configure({strict: true}) : jsonLanguage.parser;
        const parse = parser.startParse(new DocInput(Text.of(lines)));
        parse.stopAt(stop);
        const rows = [];
        try {
            let tree;
            while (!(tree = parse.advance())) {}
            tree.iterate({enter: node => rows.push([node.name, node.from, node.to])});
            return {rows};
        } catch (error) {
            assert(error instanceof SyntaxError);
            const at = / at (\d+)$/.exec(error.message);
            assert(at, error.message);
            return {error: +at[1]};
        }
    }
    for (const [name, lines] of [
        ['empty', ['']],
        ['valid pair and unpaired units', ['["😀",', '"\ud800", "\udc00"]']],
        ['pair inside overrun token', ['"long😀\\tvalue"']],
        ['pair in recovery', ['[1,😀,2]']],
        ['unpaired units in recovery', ['[1,\ud800,\udc00,2]']],
        ['content and stored breaks', ['["é\r\n",', '2]']],
        ['closing unfinished containers', ['{"😀":["\ud800"']],
        ['extra input after valid root', ['"😀" tru\udc00']],
    ]) {
        const length = Text.of(lines).length;
        for (const strict of [false, true]) {
            const stages = Array.from({length: length + 1}, (_, stop) => snapshot(lines, stop, strict));
            console.log(JSON.stringify({kind: 'stages', name, lines: lines.map(units), strict, stages}));
        }
    }
    const before = ['["😀",', '"\ud800", 1, 2, 3, "old"]'];
    const after = ['["😀",', '"\ud800", 1, 2, 3, "\udc00", 4]'];
    const stop = 8, tail = before[0].length + 1 + before[1].indexOf('old');
    console.log(JSON.stringify({kind: 'edit', before: before.map(units), after: after.map(units), stop, tail,
        prefix: snapshot(before, stop, false), complete: snapshot(after, Text.of(after).length, false)}));
    const original = ['["😀",', '"🦀",', 'true, 2, 3, {"k": "old"}]'];
    const cut = 3;
    const from = original[0].length + original[1].length + 2 + original[2].indexOf('old');
    for (const strict of [false, true]) {
        const edited = [...original.slice(0, 2), strict ? 'true, 2, 3, {"k": "new"}]' : 'true, 2, 3, {"k": "\udc00"}]'];
        console.log(JSON.stringify({kind: 'completed edit', strict, before: original.map(units), after: edited.map(units),
            stop: cut, tail: from, prefix: snapshot(original, cut, strict), original: snapshot(original, Text.of(original).length, strict),
            complete: snapshot(edited, Text.of(edited).length, strict)}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
