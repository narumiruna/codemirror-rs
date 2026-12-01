import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'usage: node snippet_zero_rank.mjs ARCHIVES');
const scratch = mkdtempSync(join(tmpdir(), 'snippet-zero-rank-'));
try {
    const modules = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState} = await modules.load('@codemirror/state');
    const {snippet, nextSnippetField, prevSnippetField, hasNextSnippetField, hasPrevSnippetField} =
        await modules.load('@codemirror/autocomplete');
    const utf8 = new TextEncoder();

    for (const [name, template, actions] of [
        ['zero before named and anonymous fields', '🧪 ${name} [${0}] ${2:文} #{} / #{0}',
            ['next', 'previous', 'next', 'next', 'next', 'next']],
        ['one billion aliases zero', '${1000000001:後} ${0:é} / #{01000000000:文} ${999999999:前}',
            ['next', 'next', 'next']],
        ['zero is final after ordinary numeric fields', '${02:é} ${1:文}${0}',
            ['next', 'next', 'previous']],
    ]) {
        let state = EditorState.create({extensions: EditorState.allowMultipleSelections.of(true)});
        let tx;
        const editor = {
            get state() { return state; },
            dispatch(transaction) { tx = transaction; state = transaction.state; },
        };
        const record = (action, handled) => {
            const doc = state.doc.toString();
            const byte = pos => utf8.encode(doc.slice(0, pos)).length;
            return {action, handled, doc,
                ranges: state.selection.ranges.map(range => [byte(range.anchor), byte(range.head)]),
                main: state.selection.mainIndex, next: hasNextSnippetField(state),
                previous: hasPrevSnippetField(state), scroll: tx?.scrollIntoView ?? false};
        };
        snippet(template)(editor, null, 0, 0);
        const steps = [record('insert', true)];
        for (const action of actions) {
            tx = undefined;
            steps.push(record(action, (action === 'next' ? nextSnippetField : prevSnippetField)(editor)));
        }
        console.log(JSON.stringify({name, template, steps}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
