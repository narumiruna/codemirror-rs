// node crates/parity-tests/tests/fixtures/lr_unit_brackets.mjs /tmp/java-assigned-pins.10yGCH
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
const rawString = ['package p', 'var _ = `([aa', 'bb])`'];
const cases = [
    {lang: 'go', name: 'token text and marked brackets',
        lines: ['package p', 'var _ = f("[😀)", ")]") // (x)']},
    {lang: 'go', name: 'recovery and a skipped wrong closer',
        lines: ['package p', 'var _ = f(a[0)', 'var _ = f(']},
    {lang: 'go', name: 'empty closedBy list leaves a marked opener',
        lines: ['package p', 'var _ = f(1)'], mode: 'empty', brackets: '<>', distance: 1},
    {lang: 'go', name: 'plain scan can cross stored lines in a raw string', lines: rawString},
    {lang: 'go', name: 'plain scan cutoff between stored lines', lines: rawString, distance: 1},
    {lang: 'lezer', name: 'token text and verified pairs',
        lines: ['@top T { ("([😀" "x])") } // (q)']},
    {lang: 'lezer', name: 'recovered and dangling delimiters',
        lines: ['@top T { (x }', '@tokens { x { $[a] }']},
    {lang: 'lezer', name: 'typed pairs override the character list and cutoff',
        lines: ['@top T { (', 'x', ') }'], brackets: '<>', distance: 1},
    {lang: 'wast', name: 'brackets in tokens with literal CR and LF',
        lines: [';; [😀\r\n] (', '(module (; [\ud800\r\n] ;) "😀" ")")']},
    {lang: 'wast', name: 'custom CR/LF pair in a token with CRLF output',
        lines: ['(module (; x\r\ny', 'z ;) "\ud800")'], brackets: '\r\n', separator: '\r\n'},
    {lang: 'wast', name: 'surrogate units as a custom pair',
        lines: ['(module "😀" "\ud800x\udc00")'], brackets: '\ud83d\ude00\ud800\udc00'},
    {lang: 'wast', name: 'missing and extra closers', lines: ['(module (func', ')', ')) (']},
    {lang: 'wast', name: 'configured node names and ancestor probing',
        lines: ['(module (func) (func) "(x)")'], mode: 'app', brackets: '[]', distance: 1},
    {lang: 'wast', name: 'marked root obeys directional boundaries', lines: ['(module)'], mode: 'root'},
    {lang: 'wast', name: 'application handle and suppressed mate',
        lines: ['(module (func) "x")'], mode: 'wastHandle'},
    {lang: 'wast', name: 'matched delimiter with empty recovery handle',
        lines: ['(func) (func'], mode: 'emptyHandle'},
    {lang: 'lezer', name: 'rule name handles independent of whole declarations',
        lines: ['A { "😀" }', 'B { "b" }'], mode: 'lezerHandle'},
    {lang: 'go', name: 'keyword handles on variable declarations',
        lines: ['package p', 'var x = "😀"', 'var y = 0'], mode: 'goHandle'},
];

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'codemirror-lr-unit-brackets.'));
try {
    const {load, pins} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    const {goLanguage: go} = await load('@codemirror/lang-go');
    const {lezerLanguage: lezer} = await load('@codemirror/lang-lezer');
    const {wastLanguage: wast} = await load('@codemirror/lang-wast');
    const {EditorState, Text} = await load('@codemirror/state');
    const {bracketMatchingHandle, forceParsing, matchBrackets} = await load('@codemirror/language');
    const {NodeProp} = await load('@lezer/common');
    const handles = (language, opener, closer, select) => language.configure({props: [
        NodeProp.closedBy.add(row => row.name == opener ? [closer] : undefined),
        NodeProp.openedBy.add(row => row.name == closer ? [opener] : undefined),
        bracketMatchingHandle.add(select),
    ]});
    const languages = {
        go, lezer, wast,
        wastHandle: handles(wast, 'App', 'String', {App: node => node.getChild('Keyword'), String: () => null}),
        emptyHandle: handles(wast, 'App', 'App', {App: node => node.getChild('⚠') || node.getChild('Keyword')}),
        lezerHandle: handles(lezer, 'RuleDeclaration', 'RuleDeclaration', {RuleDeclaration: node => node.getChild('RuleName')}),
        goHandle: handles(go, 'VarDecl', 'VarDecl', {VarDecl: node => node.getChild('var')}),
        empty: go.configure({props: [NodeProp.closedBy.add(row => row.name == '(' ? [] : undefined)]}),
        app: wast.configure({props: [
            NodeProp.closedBy.add(row => row.name == 'App' ? ['String'] : undefined),
            NodeProp.openedBy.add(row => row.name == 'String' ? ['App'] : undefined),
        ]}),
        root: wast.configure({props: [
            NodeProp.closedBy.add(row => row.isTop ? [] : undefined),
            NodeProp.openedBy.add(row => row.isTop ? [] : undefined),
        ]}),
    };
    const encode = found => {
        const span = range => range ? [range.from, range.to] : null;
        return found ? [span(found.start), span(found.end), found.matched] : null;
    };
    for (const {lang, name, lines, brackets, distance, mode, separator} of cases) {
        const extensions = [languages[mode ?? lang]];
        if (separator) extensions.push(EditorState.lineSeparator.of(separator));
        const view = {
            state: EditorState.create({doc: Text.of(lines), extensions}),
            dispatch(spec) { this.state = this.state.update(spec).state; },
        };
        assert(forceParsing(view, view.state.doc.length, 5000));
        const config = {brackets, maxScanDistance: distance};
        const probe = (at, direction) => matchBrackets(view.state, at, direction, config);
        const queries = Array.from({length: view.state.doc.length + 1}, (_, at) => {
            // The empty-selection probe order in bracketDeco, without view rendering.
            const before = probe(at, -1) || (at > 0 && probe(at - 1, 1));
            const either = before || probe(at, 1) || (at < view.state.doc.length && probe(at + 1, -1));
            return [probe(at, 1), probe(at, -1), before, either].map(encode);
        });
        console.log(JSON.stringify({lang, name, lines: lines.map(units), brackets: brackets && units(brackets), distance, mode, separator: separator && units(separator), queries}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
