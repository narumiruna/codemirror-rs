// node crates/parity-tests/tests/fixtures/lr_marked_line_endpoint.mjs <archive-root>
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-marked-line-endpoint.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {EditorState, Text} = await load('@codemirror/state');
    const {cppLanguage} = await load('@codemirror/lang-cpp');
    const {matchBrackets} = await load('@codemirror/language');
    const {NodeProp} = await load('@lezer/common');
    const cpp = cppLanguage.configure({props: [
        NodeProp.closedBy.add({LineComment: ['LineComment']}),
        NodeProp.openedBy.add({LineComment: ['LineComment']}),
    ]});
    const lines = ['// é region\r', '// endregion'], separator = '||';
    const doc = Text.of(lines), source = doc.toString();
    const byte = pos => Buffer.byteLength(source.slice(0, pos));
    const state = EditorState.create({doc, extensions: [cpp, EditorState.lineSeparator.of(separator)]});
    const range = node => node ? [byte(node.from), byte(node.to)] : null;
    const end = doc.line(1).to;
    const checks = [[end - 1, 1], [end, -1]].map(([at, dir]) => {
        const match = matchBrackets(state, at, dir);
        if (!match) throw Error('expected a configured line comment match');
        return [byte(at), dir, [range(match.start), range(match.end), match.matched]];
    });
    console.log(JSON.stringify({lines, separator, checks}));
} finally {
    rmSync(root, {recursive: true, force: true});
}
