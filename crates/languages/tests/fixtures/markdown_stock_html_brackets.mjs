// node markdown_stock_html_brackets.mjs <offline archive root> > markdown_stock_html_brackets.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'markdown-stock-html-brackets.'));
const emit = row => console.log(JSON.stringify(row));
const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
const range = node => node ? [node.from, node.to] : null;
try {
    const {pins, installed, load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {markdown, commonmarkLanguage, markdownLanguage} = await load('@codemirror/lang-markdown');
    const {matchBrackets} = await load('@codemirror/language');
    const {EditorState, Text} = await load('@codemirror/state');
    emit({packages: [...installed.keys()].sort().map(name => {
        const {version, integrity} = pins.get(name);
        return {name, version, integrity};
    })});

    const support = markdown();
    const modes = {
        stock: support,
        commonmarkFirst: [commonmarkLanguage, support],
        extendedFirst: [markdownLanguage, support],
    };
    function capture(name, lines, configs = [{}], mode = 'stock') {
        const doc = Text.of(lines);
        const state = EditorState.create({doc, extensions: modes[mode]});
        const queries = configs.map(config => {
            const matches = [];
            // Query both sides of every unit boundary, including between surrogate
            // units. Record only non-null results; the Rust test checks the rest.
            for (let at = 0; at <= doc.length; at++) {
                for (const side of [-1, 1]) {
                    const found = matchBrackets(state, at, side, config);
                    if (found) matches.push([at, side, range(found.start), range(found.end), found.matched]);
                }
            }
            return {brackets: units(config.brackets ?? ''), distance: config.maxScanDistance ?? 0, matches};
        });
        emit({name, mode, lines: lines.map(units), queries});
    }

    capture('tag names, angle delimiter nodes, noMatch, and self closing tags', [
        '😀 before', '', '<div title="\uD800😀\uDC00[()]">', '<p>é (x) &amp;', '</aside>', '<br/>', '</div>', '', '# after',
    ], [{}, {brackets: '<>()[]{}'}]);
    capture('tag-only block pairs underscore names', [
        '<My_Tag>', 'content 😀', '</My_Tag>',
    ], [{}, {brackets: '<>()[]{}'}]);
    capture('unmatched opening tags and stray closers', [
        '<section>', '<em>hello', '', 'next', '', '</wrong>',
    ]);
    capture('separate inline HTML trees share rows but not marked siblings', [
        '😀 *a <i title="(">text</i><b title=")">y</b>* ((<em>x</em>))',
    ], [{}, {brackets: '<>()[]{}'}]);
    capture('plain scan distinguishes Markdown kinds and HTML rows', [
        'prefix ( `<i>)</i>` *b)* <b title=")">c</b> )',
        'prose [a](url) `(` (x] ',
    ]);
    capture('disjoint HTML ranges and split attribute on both sides of quote gaps', [
        '> <div title="\uD83D\r(!', '> \uDE00\r\n\uD800)?">', '> <b>😀</b>', '>', '> </div>', '', 'tail',
    ], [{}, {brackets: '!>()[]{}'}, {brackets: '!?\uD83D\uDE00\uD800\uDC00'}]);
    capture('trailing quote gaps and gaps inside a comment', [
        '> > <!-- \uD800(', '> > \uDC00) -->', '> >', '', '> > <section>', '> > \uDC00(', '> >',
    ], [{}, {brackets: '<>()[]{}'}]);
    capture('forward and reverse distance cutoff across quote lines', [
        '> <div title="(', '> 😀', '> )">', '> </div>',
    ], [{}, {maxScanDistance: 1}, {maxScanDistance: 20}]);
    capture('parser-only CommonMark wins without the mounted tag handles', [
        '<div>[x]</div>',
    ], [{}], 'commonmarkFirst');
    capture('parser-only Extended wins without the mounted tag handles', [
        '<div>[x]</div>', '', '~~hello~~',
    ], [{}], 'extendedFirst');
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
