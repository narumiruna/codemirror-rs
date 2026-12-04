// node json_utf16_parse.mjs <archive-root> > json_utf16_parse.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(realpathSync(tmpdir()), 'codemirror-json-utf16-parse.'));
const toUnits = str => Array.from({length: str.length}, (_, i) => str.charCodeAt(i));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const strict = jsonLanguage.parser.configure({strict: true});
    const rows = (parser, source) => {
        const nodes = [];
        parser.parse(source).iterate({enter: node => nodes.push([node.name, node.from, node.to])});
        return nodes;
    };
    for (const [name, lines] of [
        ['empty', ['']],
        ['valid ASCII', ['{"n":-0.3e1, "vals":[true,false,null]}']],
        ['lone lead and trail in values', ['["\ud800", "\udc00"]']],
        ['lone surrogates in keys', ['{"\ud800":1,"\udc00":2}']],
        ['joined pair and reversed pair in keys', ['{"😀":1,"\udc00\ud800":2}']],
        ['literal BMP extremes', ['["\uffff", "\ufffe", "\u2028", "é"]']],
        ['bad lead value', ['[\ud800]']],
        ['bad trail value', ['[\udc00]']],
        ['bad pair value', ['[😀]']],
        ['mixed surrogate errors', ['{\ud800, "ok":\udc00😀, "done": true}']],
        ['bad noncharacter value', ['[\uffff, 1]']],
        ['invalid escape before pair', ['["\\😀", 2]']],
        ['invalid escape before isolated surrogate', ['["\\\ud800", 2]']],
        ['long DFA lookahead', ['["' + '😀'.repeat(17) + '\\z"]']],
        ['unclosed string and containers', ['{"lead": ["\ud800']],
        ['stored LF and literal CRLF', ['["😀"\r\n', ' 2]']],
        ['literal LF inside string', ['["\ud800\n"]']],
        ['stored LF inside string', ['["\ud800', '"]']],
        ['records after a missing separator', ['{"\ud800":1 "a": ["😀",0]}']],
        ['trailing unexpected units', ['"zero"\ud800😀\udc00']],
        ['complete stored lines', ['["\ud800",', '"😀",', '"\udc00"]']],
    ]) {
        const source = lines.join('\n');
        const tree = rows(jsonLanguage.parser, source);
        let strictTree = null, errorOffset = null;
        try {
            strictTree = rows(strict, source);
        } catch (error) {
            assert(error instanceof SyntaxError);
            const match = / at (\d+)$/.exec(error.message);
            assert(match, error.message);
            errorOffset = +match[1];
        }
        console.log(JSON.stringify({name, lines: lines.map(toUnits), tree, strictTree, errorOffset}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
