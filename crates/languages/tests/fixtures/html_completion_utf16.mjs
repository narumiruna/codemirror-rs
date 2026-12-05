// node html_completion_utf16.mjs <offline npm archives> > html_completion_utf16.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {setTimeout as wait} from 'node:timers/promises';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local SHA-512-pinned npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'html-completion-utf16.'));
const units = text => text.split('').map(ch => ch.charCodeAt(0));
const emit = value => console.log(JSON.stringify(value));
try {
    const {load, pins, installed} = pinnedModules(archives, scratch);
    // Prevent the shared loader from using its network fallback.
    for (const {name, version} of pins.values()) {
        const path = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(path), `missing offline archive: ${path}`);
    }
    assert.equal(pins.get('@codemirror/lang-html').version, '6.4.12');
    assert.equal(pins.get('@lezer/html').version, '1.3.13');
    const {EditorSelection, EditorState, Text} = await load('@codemirror/state');
    const {LRLanguage} = await load('@codemirror/language');
    const {ViewPlugin} = await load('@codemirror/view');
    const {acceptCompletion, autocompletion, CompletionContext, completionStatus, currentCompletions,
        pickedCompletion, setSelectedCompletion, startCompletion} = await load('@codemirror/autocomplete');
    const {html, htmlLanguage, htmlCompletionSource, htmlCompletionSourceWith} = await load('@codemirror/lang-html');
    const {cssCompletionSource} = await load('@codemirror/lang-css');
    const {parser} = await load('@lezer/html');
    const host = LRLanguage.define({parser});
    const config = {
        extraTags: {
            article: {attrs: {replacement: null}, children: ['x-row']},
            'x-panel': {attrs: {tone: ['local'], dir: ['local'], mode: ['local-mode'],
                custom: ['café', '𐐀'], empty: ['local-empty'], bare: null, 10: null, 2: null},
                children: ['x-row', 'MixedKid', 'x-row'], globalAttrs: false},
            'x-row': {attrs: {tone: ['row'], title: ['local-title']}},
            'x-none': {children: [], globalAttrs: false},
            MixedKid: {}, '100': {}, '9': {}, '01': {},
        },
        extraGlobalAttributes: {tone: ['global', '𐐀'], empty: [], mode: null,
            title: ['global-title'], '8': null, '3': null},
    };
    const configured = htmlCompletionSourceWith(config);
    const samples = ['', 'a9-_.:', '/', '/a', '<', '</', '</a', '</a>', '<a', '/a/b', '\0',
        'a b', '\u0085', '\u00a0', '\ufeff', '\u00b6', '\u00b7', '\u2028', '\r\n', 'e\n',
        '𐐀', '\ud800', '\udc00', '\uffff', "'", '"', '=', '>'];
    const lists = new Map();
    function option(item) {
        assert(Object.keys(item).every(key => ['label', 'apply', 'type', 'boost'].includes(key)));
        return [units(item.label), item.type, item.apply === undefined ? null : units(item.apply), item.boost ?? null];
    }
    function result(state, pos, source, explicit) {
        const r = source(new CompletionContext(state, pos, explicit));
        if (!r) return null;
        assert(Object.keys(r).every(key => ['from', 'to', 'options', 'validFor'].includes(key)));
        const key = JSON.stringify(r.options.map(option));
        if (!lists.has(key)) lists.set(key, lists.size);
        return [r.from, r.to, lists.get(key), r.validFor ? samples.map(value => r.validFor.test(value)) : null];
    }
    function marked(markup) {
        const parts = markup.split('¦');
        let at = 0;
        return [parts.join('').split('\n'), parts.slice(0, -1).map(part => at += part.length)];
    }
    function state(lines, lang, separator, pos, extensions = []) {
        return EditorState.create({doc: Text.of(lines), selection: EditorSelection.cursor(pos),
            extensions: [lang, EditorState.lineSeparator.of(separator), extensions]});
    }
    const cases = [
        ['empty', '¦'],
        ['content, UTF-16 pair interior, and lone units', '<MAIN>a😀\ud800b\udc00¦\n\r\u2028x¦'],
        ['pair interior in tag name', '<H><𐐀¦-tag>'],
        ['start token and name', '<¦di¦v>'],
        ['incomplete tag in a restricted parent', '<head><¦'],
        ['restricted children and case-sensitive parent', '<head>¦<tit¦le>x</title></head><HEAD>¦<tit¦le>x</title></HEAD>'],
        ['closed inner element stops closer walk', '<Outer><Inner>text¦</Inner>¦</Outer>'],
        ['duplicate and distinct case closers', '<a><a><A><é😀><¦'],
        ['incomplete close with non-ASCII source spelling', '<a😀><Q\ud800></¦'],
        ['close name and existing delimiter', '<Outer><MiXeD></¦Mi¦XeD   >'],
        ['mismatched close inside an unclosed element', '<Outer><Inner></O¦ther>'],
        ['no open tag', '</¦x¦>'],
        ['void element and implicit list item closure', '<MAIN><BR><ul><li>first<li>second</¦'],
        ['explicit self-closing syntax', '<MAIN><custom data-x¦="text"/><¦', 'selfClosing'],
        ['missing token after whitespace', '<input disabled    ¦'],
        ['local then global property names', '<input typ¦e=bu¦tton tab¦index="-1">'],
        ['attribute and tag case', '<INPUT typ¦e=bu¦tton TYPE=bu¦tton>'],
        ['known values at equals', '<div dir=¦>'],
        ['keep a matching quote on the right', '<div dir="¦rt¦"¦><div dir=\'r¦\'><p dir="¦">'],
        ['insert missing quotes', '<div dir=rt¦><div dir=\'rt¦'],
        ['attribute name and close choice without closing-tag matching', '<main><x attr¦=abc></y¦>', 'noMatch'],
        ['validity for unknown values', '<div unknown="¦a¦">'],
        ['comments, entities, and declarations', '<!doctype ht¦ml><!--he¦llo-->¦text &amp¦;¦x &#x4¦2;'],
        ['HTML is plain text, not executed', '<script>let p¦ = "x";</script><p onclick="abc¦">'],
        ['configured key order and whole tag replacement', '¦<article rep¦lacement="" ><¦x¦></article>', 'configured'],
        ['configured restricted children and uppercase lookup', '<x-panel>¦<x¦-row></x-row></x-panel><X-PANEL>¦<x¦-row></x-row></X-PANEL>', 'configured'],
        ['configured no children or globals', '<x-none att¦r="1">¦<¦x-row></x-none>', 'configured'],
        ['configured local attribute ordering and global suppression', '<x-panel to¦ne=gl¦obal dir=lt¦r mode=local¦ custom="ca¦" bare=b¦>', 'configured'],
        ['configured global precedence, empty and case', '<x-panel title="gl¦" empty=lo¦cal-empty TONE=gl¦obal>', 'configured'],
        ['configured duplicate local/global name', '<x-row to¦ne="gl¦">', 'configured'],
        ['stored break written with configured separator', '<Outer></¦\n foo>', 'host', '>!'],
        ['five-unit lookahead includes a surrogate pair', '<Outer></¦xx😀><Outer></¦xxx😀>'],
        ['body mount at opener, interior, ending and after tag', '<style>¦a{co¦lor:red}¦</style>¦', 'css'],
        ['unclosed stylesheet body ends at EOF', '<STYLE type=text/css>div{co¦lor:red}¦', 'css'],
        ['quoted and unquoted overlay boundaries', '<p style=¦"¦co¦lor:red¦"¦><p style=¦c¦olor:red¦>¦', 'css'],
        ['empty body, empty attribute and disabled MIME', '<style>¦</style><p style="¦"> <style lang=scss>¦a{co¦lor:red}¦</style>', 'css'],
        ['plain style attribute without a mount', '<p style="¦co¦lor:red¦"¦>'],
    ];
    for (const [name, markup, mode = 'host', separator = '\n'] of cases) {
        const lang = mode === 'css' ? htmlLanguage
            : ['selfClosing', 'noMatch'].includes(mode) ? host.configure({dialect: mode}) : host;
        const source = mode === 'configured' ? configured : htmlCompletionSource;
        const [lines, positions] = marked(markup);
        // Each query uses a fresh tree. Lezer reuses a cursor across queries.
        const queries = positions.map(pos => [pos, ...[false, true].map(explicit =>
            result(state(lines, lang, separator, pos), pos, source, explicit))]);
        emit({kind: 'queries', name, mode, lines: lines.map(units), separator: units(separator), queries});
    }

    const [routed, routePositions] = marked('<p¦ style="¦co¦lor:red¦"¦>');
    const support = html({autoCloseTags: false}).support;
    const route = extensions => routePositions.map(pos => state(routed, [], '\n', pos, extensions)
        .languageDataAt('autocomplete', pos, -1).map(source => source === cssCompletionSource ? 'css' : 'html'));
    emit({kind: 'routing', lines: routed.map(units), positions: routePositions,
        syntax: route(htmlLanguage), support: route(support), both: route([htmlLanguage, support])});

    async function pick(name, markup, label, source = htmlCompletionSource) {
        const [lines, [pos]] = marked(markup);
        const ext = autocompletion({interactionDelay: 0,
            compareCompletions: (a, b) => a.label < b.label ? -1 : a.label > b.label ? 1 : 0});
        const pluginSpec = ext.find(ext => ext instanceof ViewPlugin);
        assert(pluginSpec);
        const before = state(lines, host, '\n', pos, [host.data.of({autocomplete: source}), ext]);
        let picked = null;
        // Run the pinned plugin and commands, with only state dispatch stubbed.
        const view = {state: before, dispatch(spec) {
            const startState = this.state, tr = startState.update(spec);
            this.state = tr.state;
            if (tr.annotation(pickedCompletion)) picked = tr;
            plugin.update({startState, state: tr.state, transactions: [tr], selectionSet: !!tr.selection, docChanged: tr.docChanged});
        }};
        const plugin = pluginSpec.create(view);
        assert(startCompletion(view));
        for (let i = 0; i < 100 && completionStatus(view.state) === 'pending'; i++) await wait(5);
        assert.equal(completionStatus(view.state), 'active', name);
        const index = currentCompletions(view.state).findIndex(item => item.label === label);
        assert(index >= 0, name);
        const item = currentCompletions(view.state)[index];
        view.dispatch({effects: setSelectedCompletion(index)});
        assert(acceptCompletion(view));
        assert.equal(picked.annotation(pickedCompletion), item);
        assert(picked.isUserEvent('input.complete') && picked.scrollIntoView);
        emit({kind: 'pick', name, mode: source === configured ? 'configured' : 'host',
            pos, lines: lines.map(units), item: option(item),
            after: Array.from({length: view.state.doc.lines}, (_, i) => units(view.state.doc.line(i + 1).text)),
            caret: view.state.selection.main.head});
    }
    await pick('stock opening name', '😀\ud800\n<art¦', 'article');
    await pick('explicit content close', '<A😀>content¦', '</A😀>');
    await pick('slash from incomplete open', '<A😀><¦', '/A😀');
    await pick('close name keeps an existing >', '<A😀><Qpanel></qpa¦>', 'Qpanel');
    await pick('quoted value keeps the existing double quote', '<p dir="rt¦">', 'rtl');
    await pick('quoted value adds a single quote', '<p dir=\'rt¦', 'rtl');
    await pick('unquoted value inserts both quotes before >', '<p dir=rt¦>x', 'rtl');
    await pick('configured supplementary value after equals', '<x-panel custom=¦>', '𐐀', configured);
    emit({kind: 'metadata', pins: [...installed.keys()].sort().map(name => {
        const {version, integrity} = pins.get(name);
        return [name, version, integrity];
    }), samples: samples.map(units), options: [...lists.keys()].map(key => JSON.parse(key))});
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
