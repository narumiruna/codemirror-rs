// node markdown_unit_code_catalog.mjs <offline-archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'markdown-unit-catalog-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {Text} = await load('@codemirror/state');
    const {LanguageDescription, LanguageSupport} = await load('@codemirror/language');
    const {IterMode, NodeProp} = await load('@lezer/common');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {cssLanguage} = await load('@codemirror/lang-css');
    const {javascriptLanguage, typescriptLanguage} = await load('@codemirror/lang-javascript');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const units = text => text.split('').map(unit => unit.charCodeAt(0));
    const marker = new NodeProp();
    const entry = (name, alias, language) => LanguageDescription.of({name, alias,
        support: new LanguageSupport(language.configure({props: [marker.add(type => type.isTop ? name : undefined)]}))});
    const catalog = [entry('Sheet', ['CSS', 'STYLE'], cssLanguage),
        entry('Script', ['JS', 'Node', 'Dupe'], javascriptLanguage),
        entry('Typed', ['TS', 'DuPe'], typescriptLanguage),
        entry('Greek', ['ΟΣ', 'İ', '𐐀x'], jsonLanguage),
        entry('Replacement', ['�[js]', '𐐀'], cssLanguage)];
    const lookup = (name, fuzzy, catalog) => LanguageDescription.matchLanguageName(catalog, name, fuzzy)?.name ?? null;
    const names = ['CSS', 'style', 'xCSSx', 'Dupe', 'node', 'Script', 'JS', 'xjs', 'js', '[JS]',
        'js--[JS]', '[JS]js', '\u0085JS\u0085', '\ud800JS\udc00', '\ud800[js]', '�[js]',
        'tS', '  TS ', 'fooTs', 'ΟΣ', 'ος', '\ud800ΟΣ\udfff', 'Ο\ud800Σ', 'İ', 'i\u0307',
        '𐐀x', '𐐨x', '[𐐀]', '𐐀', 'x𐐀x', '', 'unknown'];
    for (const name of names) {
        for (const fuzzy of [true, false]) {
            console.log(JSON.stringify({query: units(name), fuzzy,
                forward: lookup(name, fuzzy, catalog), reverse: lookup(name, fuzzy, catalog.slice().reverse())}));
        }
    }
    const lines = ['```[JS]\uFEFFnotes', 'var obj = {x: 0};', '```', '',
        '> ```\ud800[JS]', '> let a = {', '>   x: "😀\ud800"', '> };', '> ```', '',
        '```TS', 'const a: number = 1;', '```', '',
        '```\ud800ΟΣ\udfff', 'true', '```', '', '```TOP', 'false', '```', '',
        '```CSS', 'p {color: red}', '```', '', '```', 'null', '```', '', '    []'];
    const fallback = jsonLanguage.configure({props: [marker.add({JsonText: 'Default'})]});
    const doc = Text.of(lines);
    const tree = markdown({codeLanguages: catalog, defaultCodeLanguage: fallback}).language.parser.parse(doc.toString());
    const mounts = [];
    tree.iterate({mode: IterMode.IgnoreMounts, enter(node) {
        const mount = node.tree?.prop(NodeProp.mounted);
        if (!mount || !['FencedCode', 'CodeBlock'].includes(node.name)) return;
        mounts.push({name: mount.tree.type.prop(marker), host: [node.from, node.to],
            ranges: mount.overlay.map(part => [node.from + part.from, node.from + part.to])});
    }});
    assert.deepEqual(mounts.map(mount => mount.name), ['Script', 'Script', 'Typed', 'Greek', 'Default', 'Sheet', 'Default', 'Default']);
    console.log(JSON.stringify({lines: lines.map(units), mounts}));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
