// node crates/parity-tests/tests/fixtures/language_data_catalog_defaults.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3);
const root = realpathSync(mkdtempSync(join(tmpdir(), 'language-data-defaults-')));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {languages} = await load('@codemirror/language-data');
    const {EditorState, Compartment} = await load('@codemirror/state');
    const {foldService, indentService, language, syntaxTree} = await load('@codemirror/language');
    const {EditorView, keymap} = await load('@codemirror/view');
    const stock = new Map(await Promise.all(languages.map(async entry => [entry.name, await entry.load()])));
    assert.equal(new Set(stock.values()).size, stock.size);

    const triggers = ['', '  }', '  ]', '  )', '  </tag>', 'case x:', ' default:', '  end', '  else:', 'x}'];
    const registrations = [];
    console.log(JSON.stringify({triggers}));
    for (const [name, support] of stock) {
        // PHP defaults to mixed parsing. Probe the PHP region, not the host HTML.
        const source = name === 'PHP' ? '<?php $x;' : 'x\n';
        const at = source.indexOf('x');
        const state = EditorState.create({doc: source, extensions: support});
        assert.equal(state.facet(language), support.language);
        const installed = [EditorView.inputHandler, keymap, indentService, foldService]
            .map(facet => state.facet(facet).length);
        if (installed.some(Boolean)) registrations.push([name, ...installed]);
        // Rust typed lookup omits undefined values (e.g. JSON-LD commentTokens).
        const data = key => state.languageDataAt(key, at, 1).filter(value => value !== undefined);
        const test = key => data(key).map(re => triggers.map(text => re.test(text)));
        const extras = {name: data('name'), dontIndentStates: data('dontIndentStates'),
            indentOnInut: test('indentOnInut'), electricInput: test('electricInput')};
        console.log(JSON.stringify({name, source, at,
            comments: data('commentTokens').map(({line, block}) => [line ?? null,
                block ? [block.open, block.close] : null]),
            brackets: data('closeBrackets').map(({brackets, before, stringPrefixes}) =>
                [brackets ?? null, before ?? null, stringPrefixes ?? []]),
            wordChars: data('wordChars'),
            indentOnInput: test('indentOnInput'),
            completion: data('autocomplete').map(value => Array.isArray(value) ? 'list' : typeof value),
            extras: Object.values(extras).some(values => values.length) ? extras : undefined,
        }));
    }
    // These are installed by the language bundles alone, without a setup preset.
    assert.deepEqual(registrations, [
        ['HTML', 1, 0, 0, 0], ['Jinja', 2, 0, 0, 0], ['JSX', 1, 0, 0, 0],
        ['Liquid', 2, 0, 0, 0], ['Markdown', 1, 1, 0, 1], ['PHP', 1, 0, 0, 0],
        ['TSX', 1, 0, 0, 0], ['XML', 1, 0, 0, 0], ['Vue', 1, 0, 0, 0],
        ['Angular Template', 1, 0, 0, 0],
    ]);

    // Replace the whole bundle. Stock C and C++ wrap the same parser, while
    // same-recipe legacy entries wrap separate StreamLanguages. JavaScript
    // and Sass variants have different parsers but keep their metadata facets.
    for (const [from, to] of [
        ['C', 'C++'], ['Clojure', 'ClojureScript'], ['Clojure', 'edn'], ['ClojureScript', 'edn'],
        ['sTeX', 'LaTeX'], ['SystemVerilog', 'Verilog'], ['Sass', 'SCSS'],
        ['JavaScript', 'JSX'], ['JavaScript', 'TypeScript'], ['TypeScript', 'TSX'],
    ]) {
        const a = stock.get(from), b = stock.get(to);
        const slot = new Compartment();
        const state = EditorState.create({doc: 'x\n', extensions: slot.of(a)});
        const updated = state.update({effects: slot.reconfigure(b)}).state;
        assert.equal(updated.facet(language), b.language);
        const rows = (state, support) => state.facet(support.language.data);
        console.log(JSON.stringify({from, to,
            sameLanguage: a.language === b.language,
            sameParser: a.language.parser === b.language.parser,
            sameFacet: a.language.data === b.language.data,
            sameDefaultData: rows(state, a).at(-1) === rows(updated, b).at(-1),
            sameTree: syntaxTree(state) === syntaxTree(updated),
        }));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
