// Check the pinned published prefix after editing only the unread JSON tail.
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';
import {projectedOffsets} from './editor_line_offsets.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'cm-json-tail-edit.'));
try {
    const {load} = pinnedModules(process.argv[2], scratch);
    const {EditorState} = await load('@codemirror/state');
    const {Language, ensureSyntaxTree, syntaxTree} = await load('@codemirror/language');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const now = () => 4_000_000;
    Date.now = now;
    for (const [name, ending, item, strict, opening, insert] of [
        ['strict LF tokens', '\n', '0,', true, '[', ' '],
        ['strict CRLF and UTF-8 tokens', '\r\n', '"💡",', true, '[', ' '],
        ['recovering LF tokens', '\n', '0,', false, '[', ' '],
        ['recovering malformed CRLF prefix and supplementary token', '\r\n', '"💡",', false, '[💡0,', '!'],
    ]) {
        const count = 5000;
        const source = opening + ending + (item + ending).repeat(count) + '0' + ending + ']';
        const offsets = projectedOffsets(source), target = strict ? 8_000 : 8_001;
        const state = EditorState.create({doc: source, extensions: jsonLanguage.configure({strict})});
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
        console.log(JSON.stringify({name, ending, item, count, strict, opening, insert, editAt,
            target: offsets.byteAt(target), first: offsets.byteAt(first.length), stage: offsets.byteAt(stage.length),
            published: mapped.byteAt(output.length), through: mapped.byteAt(updated.field(Language.state).context.treeLen),
            retained: syntaxTree(state) === first, depth}));
    }
    for (const strict of [false, true]) {
        const count = 6000;
        const source = '[' + '0,\n'.repeat(count) + '0\n]';
        const target = 16000;
        const state = EditorState.create({doc: source, extensions: jsonLanguage.configure({strict})});
        const first = syntaxTree(state);
        let calls = 0;
        Date.now = () => now() + (++calls > 4300 ? 11 : 0);
        const stage = ensureSyntaxTree(state, target, 10);
        Date.now = now;
        const cursor = state.field(Language.state).context.parse?.parsedPos;
        if (stage || !cursor || cursor <= first.length || cursor >= target) throw Error('unexpected pending cursor');
        const editAt = source.length - 2;
        const updated = state.update({changes: {from: editAt, insert: ' '}}).state;
        console.log(JSON.stringify({pending: true, strict, count, target, editAt, cursor,
            first: first.length, published: syntaxTree(updated).length,
            through: updated.field(Language.state).context.treeLen, retained: syntaxTree(state) === first}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
