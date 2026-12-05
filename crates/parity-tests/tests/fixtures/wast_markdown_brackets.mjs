// node crates/parity-tests/tests/fixtures/wast_markdown_brackets.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const body = ['(module', '  (func (export "界😀)("))', '  (data "界")',
    '  (; [😀', '   界', '   ] ;)', ')'];
const source = ['# 😀', '', '> ```wat', ...body.map(line => '> ' + line), '> ```', '']
    .join('\r\n');
const {byteAt} = projectedOffsets(source);
const doc = source.replaceAll('\r\n', '\n');
const at = needle => {
    const pos = doc.indexOf(needle);
    assert(pos >= 0, needle);
    return pos;
};
const moduleOpen = at('(module');
const moduleClose = at('> )\n') + 2;
const exportOpen = at('(export');
const exportClose = at('"))') + 1;
const plainOpen = at('[😀');
const plainClose = at('] ;)');
const func = at('func');
const data = at('data');
const pinNames = ['@codemirror/lang-wast', '@codemirror/language', '@codemirror/lang-markdown',
    '@codemirror/state', '@codemirror/view', '@lezer/common'];
const root = realpathSync(mkdtempSync(join(tmpdir(), 'wast-markdown-brackets-')));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), root);
    const [{wastLanguage}, {bracketMatching, bracketMatchingHandle, matchBrackets, syntaxTree},
        {markdown}, {EditorState}, {ViewPlugin}, {NodeProp}] = await Promise.all(pinNames.map(load));
    wastLanguage.parser.parse(body.join('\n')).iterate({enter(node) {
        assert(!node.type.isError, `invalid WAST at ${node.from}`);
    }});
    const packages = pinNames.map(name => {
        const {version, tarball, integrity, commit} = pins.get(name);
        return {name, version, tarball, integrity, commit};
    });
    const span = range => range ? [byteAt(range.from), byteAt(range.to)] : null;
    const hit = value => value ? [span(value.start), span(value.end), value.matched] : null;
    const calls = [];
    const apps = wastLanguage.configure({props: [
        NodeProp.closedBy.add({App: ['App']}),
        NodeProp.openedBy.add({App: ['App']}),
        bracketMatchingHandle.add({App(node) {
            const keyword = node.getChild('Keyword');
            calls.push([span(node), span(keyword)]);
            return keyword;
        }}),
    ]});
    const queries = [];
    function probe(name, head, dir, expected, options = {}, configured = false) {
        let captured = null;
        const matching = bracketMatching({...options, renderMatch(value) {
            captured = hit(value);
            return [];
        }});
        const language = configured ? apps : wastLanguage;
        const state = EditorState.create({doc: source, selection: {anchor: head}, extensions: [
            markdown({codeLanguages: info => info === 'wat' ? language : null, completeHTMLTags: false}),
            matching,
        ]});
        assert(language.isActiveAt(state, at('界')));
        assert.equal(syntaxTree(state).length, doc.length);
        const direct = hit(matchBrackets(state, head, dir, options));
        assert.deepEqual(direct, expected, name);
        calls.length = 0;
        matching.flat(Infinity).find(item => item instanceof ViewPlugin).create({state});
        queries.push({name, head: byteAt(head), options, configured, caret: captured,
            calls: calls.splice(0)});
    }
    const pair = (from, to, width = 1) => hit({start: {from, to: from + width},
        end: {from: to, to: to + width}, matched: true});
    const tiny = {brackets: '[]', maxScanDistance: 1};
    probe('module forward beyond the scan limit', moduleOpen, 1, pair(moduleOpen, moduleClose), tiny);
    probe('module backward beyond the scan limit', moduleClose + 1, -1, pair(moduleClose, moduleOpen), tiny);
    probe('skip a closing paren in the string', exportOpen, 1, pair(exportOpen, exportClose));
    probe('skip an opening paren in the string', exportClose + 1, -1, pair(exportClose, exportOpen));
    // The limit includes the full host line chunks, including the quote marks.
    probe('plain forward at host limit', plainOpen, 1, pair(plainOpen, plainClose), {maxScanDistance: 11});
    probe('plain forward below host limit', plainOpen, 1, null, {maxScanDistance: 10});
    probe('plain backward at host limit', plainClose + 1, -1, pair(plainClose, plainOpen), {maxScanDistance: 14});
    probe('plain backward below host limit', plainClose + 1, -1, null, {maxScanDistance: 13});
    // A caret at the handle start first probes the preceding paren. A direct
    // forward probe (or a caret inside the keyword) uses the configured handle.
    probe('paren before the configured handle takes precedence', func, 1, pair(func, data, 4), tiny, true);
    probe('configured child handles forward', func + 2, 1, pair(func, data, 4), tiny, true);
    probe('configured child handles backward', data + 4, -1, pair(data, func, 4), tiny, true);
    console.log(JSON.stringify({packages, source, queries}));
} finally {
    rmSync(root, {recursive: true, force: true});
}
