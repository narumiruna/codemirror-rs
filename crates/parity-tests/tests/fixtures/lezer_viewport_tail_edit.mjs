// Check the pinned published prefix after editing only the unread Lezer grammar tail.
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';
import {projectedOffsets} from './editor_line_offsets.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'cm-lezer-tail-edit.'));
try {
    const {load} = pinnedModules(process.argv[2], scratch);
    const {EditorState, Text} = await load('@codemirror/state');
    const {Language, ensureSyntaxTree, syntaxTree} = await load('@codemirror/language');
    const {lezerLanguage} = await load('@codemirror/lang-lezer');
    const now = () => 4_000_000;
    Date.now = now;
    for (const [name, ending, item, strict, separator] of [
        ['strict LF', '\n', '"item"', true, null],
        ['strict CRLF and literal CR', '\r\n', '// 😀\r "hidden"\r\n  "item"', true, '||'],
        ['recovering CRLF', '\r\n', '"鳥😀"', false, null],
        ['recovering literal CR', '\r\n', '// é\r "hidden"\r\n  "item"', false, '||'],
    ]) {
        const count = 7000, insert = ' ';
        const prefix = '@top Main {' + ending;
        const source = prefix + (item + ending).repeat(count) + '"tail"' + ending + '}';
        const offsets = projectedOffsets(source);
        const target = projectedOffsets(prefix + (item + ending).repeat(5600)).units;
        const doc = separator === null ? source : Text.of(source.split(/\r?\n/));
        const state = EditorState.create({doc, extensions: [lezerLanguage.configure({strict}),
            separator === null ? [] : EditorState.lineSeparator.of(separator)]});
        const first = syntaxTree(state);
        const stage = ensureSyntaxTree(state, target, 20);
        if (!stage || stage.length < target || syntaxTree(state) !== first) throw Error('unexpected staging');
        const offset = state.doc.length - 2;
        const editAt = offsets.byteAt(offset);
        const updated = state.update({changes: {from: offset, insert}}).state;
        const output = syntaxTree(updated);
        const bytes = Buffer.from(source);
        const changed = Buffer.concat([bytes.subarray(0, editAt), Buffer.from(insert), bytes.subarray(editAt)]).toString();
        const mapped = projectedOffsets(changed);
        const depth = [];
        output.iterate({enter(n) {
            if (depth.length < 8) depth.push([n.name,mapped.byteAt(n.from),mapped.byteAt(n.to)]);
        }});
        console.log(JSON.stringify({name, ending, item, count, strict, separator, insert, editAt,
            target: offsets.byteAt(target), first: offsets.byteAt(first.length), stage: offsets.byteAt(stage.length),
            published: mapped.byteAt(output.length), through: mapped.byteAt(updated.field(Language.state).context.treeLen),
            retained: syntaxTree(state) === first, depth}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
