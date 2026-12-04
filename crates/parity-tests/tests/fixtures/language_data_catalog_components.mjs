// node crates/parity-tests/tests/fixtures/language_data_catalog_components.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'language-data-components.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {languages} = await load('@codemirror/language-data');
    const {Compartment, EditorState, StateEffect} = await load('@codemirror/state');
    const {language, syntaxTree} = await load('@codemirror/language');
    const supports = new Set(), supportParts = new Set(), fullParts = new Set();
    const languageGroups = new Map(), parserGroups = new Map(), facetGroups = new Map();
    const firstBundles = new Map();
    const label = (map, object, name) => {
        if (!map.has(object)) map.set(object, name);
        return map.get(object);
    };
    for (const entry of languages) {
        const support = await entry.load();
        assert.ok(!supports.has(support), entry.name);
        assert.ok(!supportParts.has(support.support), entry.name);
        assert.ok(!fullParts.has(support.extension), entry.name);
        supports.add(support);
        supportParts.add(support.support);
        fullParts.add(support.extension);
        const languageGroup = label(languageGroups, support.language, entry.name);
        const parserGroup = label(parserGroups, support.language.parser, entry.name);
        const facetGroup = label(facetGroups, support.language.data, entry.name);
        assert.equal(languageGroup, parserGroup);
        const source = ({
            PHP: '<?php $x;',
            Jinja: '<p>word</p>{{ x }}',
            Liquid: '<p>word</p>{{ x }}',
            Vue: '<p>x</p>',
            'Angular Template': '<p>x</p>',
            HTML: '<p>x</p>',
            JSX: 'const a = <div title={value}>xt</div>;',
            TSX: 'const a: T = <div title={value}>xt</div>;',
        })[entry.name] ?? 'x\n';
        const at = source.indexOf('x');
        const create = extensions => EditorState.create({doc: source, extensions});
        const first = firstBundles.get(support.language);
        if (first) {
            const shared = create([first.extension, support.extension]);
            const remaining = shared.update({effects: StateEffect.reconfigure.of(support.extension)}).state;
            assert.equal(syntaxTree(remaining), syntaxTree(shared));
        } else {
            firstBundles.set(support.language, support);
        }
        const inspect = state => {
            const get = key => state.languageDataAt(key, at, 1).filter(value => value !== undefined);
            return {
                active: state.facet(language) === support.language,
                comments: get('commentTokens').map(({line, block}) => [line ?? null,
                    block ? [block.open, block.close] : null]),
                brackets: get('closeBrackets').map(({brackets, before, stringPrefixes}) =>
                    [brackets ?? null, before ?? null, stringPrefixes ?? []]),
                wordChars: get('wordChars'),
                triggers: get('indentOnInput').map(re => [' ]', ' }', ' end', 'x'].map(text => re.test(text))),
                completion: get('autocomplete').map(value => Array.isArray(value) ? 'list' : typeof value),
            };
        };
        const slot = new Compartment();
        const parserOnly = create([support.language, slot.of([])]);
        const supportOnly = create(support.support);
        assert.equal(supportOnly.facet(language), null);
        const combined = parserOnly.update({effects: slot.reconfigure(support.support)}).state;
        assert.deepEqual(inspect(combined), inspect(create(support.extension)));
        assert.equal(syntaxTree(combined), syntaxTree(parserOnly));
        const withData = create([support.language, support.language.data.of({catalogFacet: entry.name})]);
        const facetAt = [-1, 1].map(side => Array.from({length: source.length + 1}, (_, pos) =>
            withData.languageDataAt('catalogFacet', pos, side).includes(entry.name)));
        assert.ok(facetAt.some(positions => positions.some(Boolean)), entry.name);
        const removed = combined.update({effects: slot.reconfigure([])}).state;
        assert.equal(syntaxTree(removed), syntaxTree(parserOnly));
        assert.deepEqual(inspect(removed), inspect(parserOnly));
        console.log(JSON.stringify({name: entry.name, source, at,
            parserName: support.language.name, allowsNesting: support.language.allowsNesting,
            languageGroup, facetGroup, facetAt,
            parserOnly: inspect(parserOnly), supportOnly: inspect(supportOnly), combined: inspect(combined)}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
