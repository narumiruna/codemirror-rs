// node xml_markdown_schema_utf16.mjs <offline archive root> > xml_markdown_schema_utf16.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'supply the local npm archive directory');
const scratch = mkdtempSync(join(tmpdir(), 'xml-markdown-schema-utf16.'));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
try {
    const {pins, load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {CompletionContext, insertCompletionText} = await load('@codemirror/autocomplete');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {EditorState, Text} = await load('@codemirror/state');
    const {LanguageSupport, languageDataProp, defineLanguageFacet} = await load('@codemirror/language');
    const {completeFromSchema, xmlLanguage} = await load('@codemirror/lang-xml');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const source = completeFromSchema([
        {name: 'root', top: true, children: ['leaf'], textContent: ['text\ud800'], attributes: ['mode']},
        {name: 'leaf', attributes: ['mode']},
        {name: 'emoji😀\udc00', top: true},
    ], [
        {name: 'mode', values: ['one', '\ud800two']}, {name: 'global', global: true},
    ]);
    const supporting = xmlLanguage.data.of({autocomplete: source});
    const alternate = defineLanguageFacet();
    const configured = xmlLanguage.configure({props: [languageDataProp.add(node => node.isTop ? alternate : undefined)]});
    const bundle = (withSupport) => markdown({
        codeLanguages: word => word === 'mx' ? xmlLanguage : word === 'json' ? jsonLanguage : word === 'facet' ? configured : null,
        defaultCodeLanguage: withSupport ? new LanguageSupport(xmlLanguage, supporting) : xmlLanguage,
        completeHTMLTags: false,
    });
    const header = ['Header 😀\ud800', ''];
    const fence = (lines, info = 'mx') => [...header, `\`\`\`${info}`, ...lines, '```', ''];
    const quote = (lines, close = true) => [...header, '> ```other', ...lines.map(line => `> ${line}`), ...(close ? ['> ```'] : [])];
    const cases = [
        ['named-root', fence(['<ro¦ot/>'])],
        ['first-segment-start', fence(['¦<root/>'])],
        ['closing-tag', quote(['<root>', '</roo¦>'])],
        ['quote-prefix-inside-gap', [...header, '> ```other', '> <root/>', '>¦ <leaf/>', '> ```']],
        ['quote-segment-edge', quote(['<root/>¦', '<leaf/>'])],
        ['quote-start-of-range', quote(['<root>', '¦<leaf/>', '</root>'])],
        ['closed-fence-end', quote(['<root/>¦'])],
        ['unclosed-fence-end', quote(['<root/>¦'], false)],
        ['indented-block-end', [...header, '    <root/>¦', '']],
        ['unfinished-element-end', quote(['<root>', '  \ud800😀¦'])],
        ['attribute-value', quote(['<root mode="o¦"/>'])],
        ['attribute-name', quote(['<root mo¦de="one"/>'])],
        ['text-before-gap', quote(['<root> ¦ ', '</root>'])],
        ['text-after-gap', quote(['<root>', ' ¦ ', '</root>'])],
        ['between-surrogates', quote(['<emoji\ud83d¦\ude00\udc00/>'])],
        ['mismatched-close', quote(['<未知\ud800>', '</未¦>'])],
        ['foreign-parser', fence(['"😀¦"'], 'json')],
        ['changed-facet', fence(['<ro¦ot/>'], 'facet'), true],
        ['support-not-installed', fence(['<ro¦ot/>']), false],
        ['literal-and-stored-breaks', quote(['<root>\r\n<leaf glo¦bal="1"/>', '</root>'])],
        ['finished indented XML in a continuing quote', [...header, '>     <root/>¦', '>', '> prose']],
        ['finished indented XML at the end of a quote', [...header, '>     <root/>¦', '', 'prose']],
        ['finished indented XML in a continuing list', [...header, '-     <root>', '      </root>¦', '- next']],
        ['finished indented XML at the end of a list', [...header, '-     <root>', '      </root>¦', '', 'prose']],
        ['unfinished indented XML in a continuing quote', [...header, '>     <root>¦', '>', '> prose']],
        ['attribute value in a continuing quote', [...header, '>     <root mode="o¦"/>', '>', '> prose']],
        ['unclosed fence in a continuing list', [...header, '- ```mx', '  <root/>¦', '- next']],
        ['unclosed fence at the end of a list', [...header, '- ```mx', '  <root/>¦']],
    ];
    for (const [name, marked, withSupport = true] of cases) {
        const index = marked.findIndex(line => line.includes('¦'));
        assert(index >= 0);
        const at = marked.slice(0, index).reduce((amount, line) => amount + line.length + 1, 0) + marked[index].indexOf('¦');
        const lines = marked.map(line => line.replace('¦', ''));
        const state = EditorState.create({doc: Text.of(lines), extensions: [bundle(withSupport), EditorState.lineSeparator.of('||')]});
        const registered = state.languageDataAt('autocomplete', at, -1);
        assert(registered.every(callback => callback === source));
        const direct = [false, true].map(explicit => {
            const result = source(new CompletionContext(state, at, explicit));
            return result && {
                from: result.from, to: result.to ?? null,
                options: result.options.map(({label, type, boost = 0}) => [units(label), type, boost]),
                validity: ['', '<root', '😀', '\udc00', 'x y', '"one"', '"one other"'].map(text => result.validFor.test(text)),
            };
        });
        let pick = null;
        if (['attribute-value', 'closing-tag', 'mismatched-close', 'finished indented XML at the end of a quote',
            'unfinished indented XML in a continuing quote', 'attribute value in a continuing quote'].includes(name)) {
            const result = source(new CompletionContext(state, at, true));
            const caret = state.update({selection: {anchor: at}}).state;
            const edit = caret.update(insertCompletionText(caret, result.options.at(-1).label, result.from, result.to ?? at));
            pick = {lines: edit.state.doc.toJSON().map(units), caret: edit.state.selection.main.head};
        }
        const {version, integrity} = pins.get('@codemirror/lang-xml');
        console.log(JSON.stringify({name, version, integrity, withSupport, lines: lines.map(units), at, registered: registered.length, direct, pick}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
