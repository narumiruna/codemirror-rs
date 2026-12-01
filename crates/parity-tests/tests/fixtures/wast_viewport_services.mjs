// Replay fold, bracket matching, and quote input on published WAST syntax.
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';
import {projectedOffsets} from './editor_line_offsets.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'cm-wast-viewport-services.'));
try {
    const {load} = pinnedModules(process.argv[2], scratch);
    const {EditorState} = await load('@codemirror/state');
    const {foldable, foldNodeProp, matchBrackets} = await load('@codemirror/language');
    const {closeBrackets, insertBracket} = await load('@codemirror/autocomplete');
    const {NodeProp} = await load('@lezer/common');
    const {wastLanguage} = await load('@codemirror/lang-wast');
    const cases = [
        ['stock mixed endings', false, null, '(module\r\n  (func\r\n    (data ¦"猫 ! ¦?"))\r (; אב\r\n body ;))'],
        ['configured fold and bracket rows', true, null, '(module\n  (i32.const 42\n    (data ¦"💡! ¦?"))\n)'],
        ['explicit LF preserves CR in a comment', false, '\n', '(module ;; ($💡)\r inner\n  (data ¦"猫 ! ¦?")\n)'],
    ];
    for (const [name, custom, separator, marked] of cases) {
        let source = '';
        const quoteHeads = [];
        for (const char of marked) {
            if (char === '¦') quoteHeads.push(source.replace(/\r\n/g,'\n').length);
            else source += char;
        }
        const language = custom ? wastLanguage.configure({props: [
            NodeProp.closedBy.add({Keyword: ['Number']}),
            NodeProp.openedBy.add({Number: ['Keyword']}),
            foldNodeProp.add({App: node => ({from: node.from + 2, to: node.to - 1})}),
        ]}) : wastLanguage;
        const state = EditorState.create({doc: source, extensions: [language, closeBrackets(),
            separator === null ? [] : EditorState.lineSeparator.of(separator)]});
        const text = state.doc.toString(), {byteAt} = projectedOffsets(source);
        const range = hit => hit ? [byteAt(hit.from), byteAt(hit.to)] : null;
        const folds = [], brackets = [], quotes = [];
        for (let i=1; i<=state.doc.lines; i++) {
            const {from,to} = state.doc.line(i);
            folds.push([byteAt(from),byteAt(to), range(foldable(state,from,to))]);
        }
        const positions = new Set();
        for (const {index} of text.matchAll(/[()]|i32\.const|42/gu)) {
            positions.add(index);
            positions.add(index+1);
        }
        for (const head of [...positions].sort((a,b) => a-b)) {
            const config = {brackets: '()'};
            const hit = matchBrackets(state, head, -1, config)
                || (head > 0 && matchBrackets(state, head-1, 1, config))
                || matchBrackets(state, head, 1, config)
                || (head < text.length && matchBrackets(state, head+1, -1, config));
            brackets.push([byteAt(head), hit ? [range(hit.start),range(hit.end),hit.matched] : null]);
        }
        for (const head of quoteHeads) {
            const tx = insertBracket(state.update({selection: {anchor: head}}).state, '"');
            const changes = [];
            if (tx) tx.changes.iterChanges((from,to,_start,_end,insert) => changes.push([byteAt(from),byteAt(to),insert.toString()]));
            quotes.push([byteAt(head), tx ? changes : null, tx ? tx.newSelection.main.head-head : null]);
        }
        console.log(JSON.stringify({name, source, separator, custom, folds, brackets, quotes}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
