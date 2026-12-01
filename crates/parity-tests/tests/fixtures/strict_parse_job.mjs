// node strict_parse_job.mjs <archive-root> > strict_parse_job.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(realpathSync(tmpdir()), 'codemirror-json-strict.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {wastLanguage} = await load('@codemirror/lang-wast');
    const {EditorState} = await load('@codemirror/state');
    const json = [
        ['array with projected breaks', '\r\n[1,\r\n  {"x": "😀é"},\rfalse\n]', ['[', '1', '{', '😀é"', '},', 'false', ']']],
        ['bad escape after a valid prefix', '[ "é",\r\n"😀", "\\q" ]', ['[', '"é",', '"😀",', '"\\q"', ']']],
        ['trailing comma in nested value', '{"字": [true, false,\r\n]}', ['{', '[', 'true,', 'false,', ']', '}']],
        ['missing final delimiter', ' {\r\n  "k": [0, "🚀"]', ['{', '[', '"🚀"', ']']],
        ['second root value is invalid', '  [1]\r\n"😀"', ['[', ']', '\n', '"😀"']],
        ['empty source rejects at EOF', '', ['']],
    ];
    const wast = [
        ['module with data and a supplementary character', ';; 🚀\r\n(module\r\n  (memory 1)\r  (data (i32.const 0) "é😀"))', [';;', 'module', 'memory', 'data', '😀"', '))']],
        ['unexpected token after a complete instruction', '(func\r\n i32.const 1 )]', ['(', 'func', 'i32.const', '1', ')', ']']],
        ['unterminated nested module', '(module\r (func (param i32)', ['(', '(func', '(param', ')']],
        ['comments and nested terms', '(; outer (; 😀 ;) ;)\r\n(module (func (nop)))', ['(; outer', '😀', 'module', 'nop', ')))']],
        ['empty source', '', ['']],
    ];
    const groups = [['json', jsonLanguage, json], ['wast', wastLanguage, wast]];
    for (const [grammar, language, cases] of groups) {
        const parser = language.configure({strict: true}).parser;
        for (const row of cases) compare(grammar, parser, row);
    }
    function compare(grammar, parser, [name, source, markers]) {
        const state = EditorState.create({doc: source});
        const normalized = state.doc.toString();
        const {units, byteAt} = projectedOffsets(source);
        const points = [...new Set([...markers.map(marker => {
            const at = normalized.indexOf(marker);
            assert(at >= 0);
            return at;
        }), units])].sort((a, b) => a - b);
        const cuts = points.map(at => {
            try {
                const parse = parser.startParse(normalized);
                parse.stopAt(at);
                let tree;
                for (let i = 0; i < normalized.length * 4 + 10 && !tree; ++i) tree = parse.advance();
                assert(tree, 'pin did not finish in the test budget');
                const nodes = [];
                let depth = 0;
                tree.iterate({enter(node) { nodes.push([depth++, node.type.id, byteAt(node.from), byteAt(node.to)]); }, leave() { --depth; }});
                return {at: byteAt(at), nodes};
            } catch (error) {
                const match = /^No parse at (\d+)$/.exec(error.message);
                assert(match, String(error));
                return {at: byteAt(at), error: byteAt(Number(match[1]))};
            }
        });
        console.log(JSON.stringify({grammar, name, source, cuts}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
