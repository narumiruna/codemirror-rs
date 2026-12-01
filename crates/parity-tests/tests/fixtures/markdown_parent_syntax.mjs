// Replay expansion through fenced JSON and WAST trees and their owning Markdown nodes.
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';
import {projectedOffsets} from './editor_line_offsets.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'cm-markdown-parent-syntax.'));
try {
    const {load} = pinnedModules(process.argv[2], scratch);
    const {EditorState, EditorSelection} = await load('@codemirror/state');
    const {selectParentSyntax} = await load('@codemirror/commands');
    const {LanguageDescription} = await load('@codemirror/language');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {json} = await load('@codemirror/lang-json');
    const {wast} = await load('@codemirror/lang-wast');
    const host = markdown({codeLanguages: [LanguageDescription.of({name: 'JSON', support: json()}),
        LanguageDescription.of({name: 'WAST', support: wast()})]});
    const cases = [
        ['Markdown prose', '# Greeting *w¦orld*\n\nSecond line.', 0],
        ['nested JSON', '猫\n\n```json\n{"label":["v¦alue",42]}\n```\n\nAfter.', 0],
        ['quoted JSON from a later segment', '> ```json\r\n> {\r\n>   "💡": ["a¦b"]\r\n> }\r\n> ```', 0],
        ['a Markdown marker between segments', '> ```json\n> [\n¦> "💡"\n> ]\n> ```', 0],
        ['JSON at the end of a segment', '> ```json\r\n> [\r\n> "猫"¦\r\n> ]\r\n> ```', 0],
        ['separate JSON and prose carets', '*fi¦rst*\n\n```json\n{ "x": t¦rue }\n```\n', 1],
        ['reversed range spanning a JSON property', '```json\n{ "key": ¦[123]¦, "other": 0 }\n```', 0, true],
        ['blank line in an unclosed JSON fence', '> ```json\n> [\n> ¦  ', 0],
        ['nested WAST', '猫\n\n```wast\n(module (func (i32.co¦nst 42)))\n```\n\nAfter.', 0],
        ['quoted WAST after a gap', '> ```wast\r\n> (module\r\n>   (data "💡¦猫")\r\n> )\r\n> ```', 0],
        ['a Markdown marker between WAST segments', '> ```wast\n> (module\n¦> (func)\n> )\n> ```', 0],
        ['WAST at the end of a segment', '> ```wast\r\n> (module\r\n> (data "猫")¦\r\n> )\r\n> ```', 0],
        ['separate WAST and prose carets', '*fi¦rst*\n\n```wast\n(module (fu¦nc))\n```\n', 1],
        ['reversed range spanning a WAST app', '```wast\n(module ¦(func)¦ (nop))\n```', 0, true],
        ['blank line in an unclosed WAST fence', '> ```wast\n> (module (func)\n> ¦  ', 0],
        ['JSON, WAST and Markdown carets', '*tow¦n*\n\n```json\n{"x":tr¦ue}\n```\n\n```wast\n(module (i32.con¦st 7))\n```', 2],
    ];
    for (const [name, marked, main, reverse] of cases) {
        let source = '';
        const heads = [];
        for (const char of marked) {
            if (char === '¦') heads.push(source.replace(/\r\n?/g, '\n').length);
            else source += char;
        }
        const offsets = projectedOffsets(source);
        const ranges = reverse ? [EditorSelection.range(heads[1], heads[0])] : heads.map(at => EditorSelection.cursor(at));
        let state = EditorState.create({doc: source, selection: EditorSelection.create(ranges, main),
            extensions: [EditorState.allowMultipleSelections.of(true), host]});
        const snapshot = () => ({main: state.selection.mainIndex,
            ranges: state.selection.ranges.map(r => [offsets.byteAt(r.anchor), offsets.byteAt(r.head), r.undirectional])});
        const start = snapshot();
        const steps = [];
        for (let step = 0; step < 10; step++) {
            const done = selectParentSyntax({state, dispatch: tr => { state = tr.state; }});
            steps.push({done, ...snapshot()});
            if (!done) break;
        }
        console.log(JSON.stringify({name, source, start, steps}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
