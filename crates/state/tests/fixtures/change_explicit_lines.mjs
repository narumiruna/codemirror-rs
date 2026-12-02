// node crates/state/tests/fixtures/change_explicit_lines.mjs <archive-root>
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-change-explicit-lines.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {ChangeSet, EditorState, Text} = await load('@codemirror/state');
    const spec = ([from, to, lines]) => ({from, to, insert: Text.of(lines)});
    for (const [name, lines, edit, next, concurrent, protect] of [
        ['replace including a logical boundary', ['a\nb', 'c\r', 'tail'],
            [4, 7, ['X\nY', 'Z\r']], [5, 6, ['+', 'x\n']], [1, 1, ['Q\n']], [5, 6]],
        ['change only line markers', ['a', 'b'],
            [0, 3, ['a\nb']], [0, 1, ['x\n']], [2, 2, ['p', 'q']], [2, 3]],
        ['insert LF after a content CR', ['a\r'],
            [2, 2, ['', 'b']], [3, 4, ['end\r\n']], [0, 1, ['x']], [0, 1]],
    ]) {
        const doc = Text.of(lines);
        const state = EditorState.create({doc});
        const base = state.changes(spec(edit));
        const result = state.update({changes: base}).state;
        const through = state.changes(spec(concurrent));
        const over = through.apply(doc);
        const composed = base.compose(result.changes(spec(next)));
        const mapped = base.map(through);
        const guarded = EditorState.create({doc,
            extensions: EditorState.changeFilter.of(() => protect),
        }).update({changes: spec(edit)});
        console.log(JSON.stringify({name, lines, edit, next, concurrent, protect,
            base: base.toJSON(), result: result.doc.toJSON(),
            inverse: base.invert(doc).toJSON(),
            decoded: ChangeSet.fromJSON(base.toJSON()).apply(doc).toJSON(),
            compose: composed.toJSON(), composed: composed.apply(doc).toJSON(),
            map: mapped.toJSON(), mapped: mapped.apply(over).toJSON(),
            filter: guarded.changes.toJSON(), filtered: guarded.state.doc.toJSON(),
        }));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
