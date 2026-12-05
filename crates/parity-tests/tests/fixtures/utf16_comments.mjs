// node crates/parity-tests/tests/fixtures/utf16_comments.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const H = '\ud800', L = '\udfff';
const C = ['/*', '*/'];
const standard = [{id: 'default', line: '//', block: C}];
const cases = [
    {name: 'align by unit indentation and keep markers on nonblank stored lines',
        lines: ['\t 😀x', '\u00a0y\r\n' + L, '  ', H + 'z', 'outside'],
        ranges: [[[5, 0], [1, 3]]], providers: [{id:'unit line', line:H + '#'}], separator: '::',
        commands: ['toggleLineComment', 'toggleLineComment']},
    {name: 'line commenting reads one datum per selection and can mix languages',
        lines: ['  😀x', '\t  y', 'outside', '\u00a0 ' + H + 'z'], ranges: [[[1, 3], [3, 0]], [[4, 2]]], main: 1,
        providers: [{id:'earlier', before: 10, line:'//', prec:'high'}, {id:'rest', line:'#'}],
        commands: ['lineComment']},
    {name: 'add to all eligible lines including already marked ones',
        lines: [' //one', '   two', ' untouched'], ranges: [[[1, 1], [3, 0]]],
        commands: ['lineComment', 'lineUncomment']},
    {name: 'a single blank line receives a marker', lines: ['  ', 'after'], ranges: [[[1, 2]]],
        commands: ['toggleLineComment', 'lineUncomment']},
    {name: 'an empty document receives a marker', lines: [''], ranges: [[[1, 0]]], commands: ['lineComment']},
    {name: 'multiple blank lines do not receive markers', lines: ['\t', ' ', ''], ranges: [[[1, 0], [3, 0]]],
        commands: ['toggleLineComment', 'lineUncomment']},
    {name: 'disjoint selections on one line make exactly one prefix edit',
        lines: ['x😀' + H + 'yz'], ranges: [[[1, 0]], [[1, 2]], [[1, 4], [1, 5]]], main: 2,
        commands: ['toggleLineComment', 'toggleLineComment']},
    {name: 'explicit none from a higher-priority provider masks the fallback', lines: ['  x', ' y'],
        ranges: [[[1, 1]], [[2, 1]]], providers: [{id:'mask', before: 1, prec:'high'}, ...standard],
        commands: ['toggleLineComment']},
    {name: 'prefer line uses only main selection to choose the style', lines: ['x', '   😀y'], ranges: [[[1, 0]], [[2, 5]]], main: 1,
        providers: [{id:'early block', before: 2, block:C}, ...standard], commands: ['toggleComment']},
    {name: 'prefer line falls back to block by line and probes the indented start',
        lines: ['  😀a', 'b', '  c'], ranges: [[[1, 3], [3, 0]], [[3, 1]]],
        providers: [{id:'block only', block:C}], commands: ['toggleComment', 'toggleBlockCommentByLine']},
    {name: 'block by line groups two selections in the same stored line',
        lines: ['  abc😀', H], ranges: [[[1, 3]], [[1, 6]]], main: 1,
        commands: ['toggleBlockCommentByLine', 'toggleBlockCommentByLine']},
    {name: 'block requires data for every selected region and queries all ranges', lines: ['abc', 'def', 'x'],
        ranges: [[[1, 1]], [[2, 1]], [[3, 0]]], providers: [{id:'first', before: 4, block:C},{id:'rest', line:'#'}],
        commands: ['toggleBlockComment']},
    {name: 'block wraps a reversed surrogate-interior range with raw unit markers',
        lines: ['a😀x', L], ranges: [[[1, 3], [1, 2]]], providers: [{id:'lone tokens', block:[H + '!', '?' + L]}],
        commands: ['blockComment', 'blockUncomment']},
    {name: 'block wraps a caret with adjacent sections and leaves selection implicit', lines: ['a😀x'], ranges: [[[1, 2]]],
        commands: ['blockComment']},
    {name: 'keep overlapping shared-slash deletion geometry', lines: ['x', ' /*/ ' + H], ranges: [[[2, 1], [2, 4]]],
        commands: ['blockUncomment']},
    {name: 'explicit add leaves a detectable shared slash alone', lines: ['/*/'], ranges: [[[1, 3], [1, 0]]],
        commands: ['blockComment']},
    {name: 'block toggle wraps only the unmarked range', lines: ['/*/ a', ' xyz' + L],
        ranges: [[[1, 0], [1, 3]], [[2, 1], [2, 4]]], commands: ['toggleBlockComment', 'toggleBlockComment']},
    {name: 'outer removal trims exactly one whitespace unit per side', lines: ['a /*\t\u00a0x\t\t*/ b'],
        ranges: [[[1, 6], [1, 7]]], commands: ['blockUncomment']},
    ...[48,49].map(n => ({name:`outer ${n + 2}-unit search margin`, lines: ['/*' + ' '.repeat(n) + '😀x */'],
        ranges: [[[1, n+2], [1, n+5]]], commands: ['blockUncomment']})),
    ...[48,49].map(n => ({name:`inner ${n + 2}-unit edge window on a long selection`,
        lines: [' '.repeat(n) + '/*' + '🦀'.repeat(52) + '*/' + ' '.repeat(n)], ranges: [[[1, 0], [1, n*2+108]]], commands: ['blockUncomment']})),
    {name: 'stored LF participates in the outer one-unit margin while literal CR is content',
        lines: ['/*\r', 'word', '*/'], ranges: [[[2, 0], [2, 4]]], commands: ['blockUncomment']},
    {name: 'expanded CRLF can make a rendered removal coordinate invalid',
        lines: ['/*', 'word', '*/'], separator: '\r\n', ranges: [[[2, 0], [2, 4]]], commands: ['blockUncomment']},
    {name: 'same expanded geometry is not checked when already commented in add mode',
        lines: ['/*', 'word', '*/'], separator: '\r\n', ranges: [[[2, 0], [2, 4]]], commands: ['blockComment']},
    {name: 'a custom separator is rendered in a detection window', lines: ['/*', 'x', '*/'], separator: '\t ',
        ranges: [[[1, 0], [3, 2]]], commands: ['toggleBlockComment']},
    {name: 'a marker can reparse its units under the current separator', lines: ['a', 'b'], separator: '/ ',
        ranges: [[[2, 0]]], providers: [{id:'same', line:'/'}], commands: ['lineComment']},
    {name: 'prefer probes read-only metadata before the guard but explicit commands do not',
        lines: ['  x'], ranges: [[[1, 2]]], readOnly:true,
        commands: ['toggleComment', 'lineComment', 'toggleBlockCommentByLine', 'blockUncomment']},
    {name: 'empty line marker falls back to a block with an empty opener', lines: ['  x😀'], ranges: [[[1, 4]]],
        providers: [{id:'empty line and open', line:'', block:['', '*/']}], commands: ['toggleComment', 'toggleComment']},
    {name: 'present block with an empty closer wraps and unwraps a surrogate interior', lines: ['a😀x', L],
        ranges: [[[1, 2], [1, 3]]], providers: [{id:'empty close', block:[H + '!', '']}],
        commands: ['blockComment', 'blockUncomment']},
    {name: 'two empty block markers can remove flank whitespace or dispatch an empty edit', lines: ['< 😀 >'],
        ranges: [[[1, 2], [1, 4]]], providers: [{id:'empty pair', block:['', '']}],
        commands: ['blockUncomment', 'toggleBlockComment', 'blockComment']},
    {name: 'first positioned empty block pair masks a later stock marker pair', lines: ['/*x*/' + H],
        ranges: [[[1, 2], [1, 3]]], providers: [{id:'empty pair', before:3, prec:'high', block:['', '']}, ...standard],
        commands: ['toggleBlockComment', 'blockComment']},
    {name: 'explicit line uncomment without markers is unhandled', lines: ['x'], ranges: [[[1, 0]]], commands: ['lineUncomment']},
];

assert.equal(process.argv.length, 3, 'provide a verified npm archive directory');
const scratch = mkdtempSync(join(tmpdir(), 'utf16-comments.'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), scratch);
    assert.equal(pins.get('@codemirror/commands').version, '6.11.2');
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    const {EditorState, EditorSelection, Text, Transaction, Prec} = await load('@codemirror/state');
    const commands = await load('@codemirror/commands');
    const units = text => Array.from({length:text.length}, (_,i) => text.charCodeAt(i));
    const snapshot = selection => ({main:selection.mainIndex,ranges:selection.ranges.map(r =>
        [r.anchor,r.head,r.assoc,r.bidiLevel,r.goalColumn??null,r.undirectional])});
    for (const item of cases) {
        const providers = item.providers ?? standard;
        let calls = [];
        const exts = [EditorState.allowMultipleSelections.of(true), EditorState.readOnly.of(item.readOnly ?? false)];
        if (item.separator !== undefined) exts.push(EditorState.lineSeparator.of(item.separator));
        for (const info of providers) {
            const {id, before, line, block, prec} = info;
            const ext = EditorState.languageData.of((_,pos,bias) => {
                assert.equal(bias,1,item.name);
                calls.push([id,pos]);
                return before !== undefined && pos >= before ? [] : [{commentTokens:{line, block:block && {open:block[0],close:block[1]}}}];
            });
            exts.push(prec ? Prec[prec](ext) : ext);
        }
        const doc = Text.of(item.lines);
        const at = ([line,col]) => {
            assert(col <= doc.line(line).length,item.name);
            return doc.line(line).from + col;
        };
        let state = EditorState.create({doc,extensions:exts,selection:EditorSelection.create(item.ranges.map(([anchor,head=anchor]) =>
            EditorSelection.range(at(anchor),at(head),10.5,2,-1)),item.main??0)});
        const before = snapshot(state.selection);
        const steps = item.commands.map(command => {
            let dispatch;
            calls = [];
            let handled = false, error = false;
            try {
                handled = commands[command]({state,dispatch(value) { assert.equal(dispatch,undefined); dispatch=value; }});
            } catch (e) {
                assert(e instanceof RangeError && /Invalid change range/.test(e.message), `${item.name}: ${e}`);
                error = true;
            }
            assert.equal(handled,Boolean(dispatch),item.name);
            const after = dispatch ? {changes:JSON.stringify(dispatch.changes.toJSON()), inverse:JSON.stringify(dispatch.changes.invert(state.doc).toJSON()),
                lines:dispatch.newDoc.toJSON().map(units),selection:snapshot(dispatch.newSelection),explicit:!!dispatch.selection,
                scroll:dispatch.scrollIntoView,event:dispatch.annotation(Transaction.userEvent)??null} : null;
            if (dispatch) state = dispatch.state;
            return {command,calls,error,after};
        });
        console.log(JSON.stringify({name:item.name, lines:item.lines.map(units), separator:item.separator, readOnly:item.readOnly,
            providers:providers.map(({line,block,...info}) => ({...info,line:line === undefined ? undefined : units(line),block:block?.map(units)})),before,steps}));
    }
} finally {
    rmSync(scratch,{recursive:true,force:true});
}
