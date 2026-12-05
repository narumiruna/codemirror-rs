// node crates/parity-tests/tests/fixtures/language_data_catalog_composition.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'language-data-composition.'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), scratch);
    assert.equal(pins.get('@codemirror/language-data').version, '6.5.2');
    const {languages} = await load('@codemirror/language-data');
    const {Compartment, EditorState} = await load('@codemirror/state');
    const {language, syntaxTree} = await load('@codemirror/language');
    const bundles = new Map();
    const classes = new Map();
    for (const [root, doc, markers, names] of [
        ['HTML', '<main><script>const sample = 1; sam</script><style>main { color: red }</style></main>',
            {markup: 'main', script: 'sample', style: 'color'},
            ['HTML', 'Markdown', 'PHP', 'Vue', 'Angular Template', 'Jinja', 'Liquid',
                'JavaScript', 'JSX', 'TypeScript', 'TSX', 'CSS']],
        ['JavaScript', 'const sample = 1; sam', {script: 'sample'}, ['HTML', 'JavaScript', 'TypeScript']],
        ['SCSS', 'main { color: red }', {style: 'color'}, ['Sass', 'SCSS']],
    ]) {
        for (const name of names) {
            if (!bundles.has(name)) {
                const entry = languages.find(entry => entry.name === name);
                assert.ok(entry, name);
                bundles.set(name, await entry.load());
            }
        }
        const parser = bundles.get(root).language;
        if (root === 'SCSS') {
            assert.notEqual(parser, bundles.get('Sass').language);
            assert.equal(parser.data, bundles.get('Sass').language.data);
        }
        const probes = Object.entries(markers).map(([name, marker]) => {
            const start = doc.indexOf(marker);
            assert.ok(start >= 0);
            return [name, start + 1]; // Inside the token, not at a language boundary.
        });
        const slot = new Compartment();
        const bare = EditorState.create({doc, extensions: [parser, slot.of([])]});
        const tree = syntaxTree(bare);
        const install = (state, names) => state.update({effects: slot.reconfigure(
            names.map(name => bundles.get(name).support))}).state;
        const lookup = state => {
            assert.equal(state.facet(language), parser);
            assert.equal(syntaxTree(state), tree);
            return probes.map(([, at]) => state.languageDataAt('autocomplete', at, -1));
        };
        const empty = probes.map(() => []);
        assert.deepEqual(lookup(bare), empty);
        const isolated = Object.fromEntries(names.map(name => [name,
            lookup(install(bare, [name])).map(sources => sources.map(source => {
                assert.equal(typeof source, 'function');
                if (!classes.has(source)) classes.set(source, classes.size);
                return classes.get(source);
            }))
        ]));
        const encode = state => lookup(state).map(sources => sources.map(source => {
            assert.ok(classes.has(source), 'composition introduced an unknown callable');
            return classes.get(source);
        }));
        // Store only isolated traces. Check that they predict the raw order of
        // each pinned pair, including duplicates from separate support groups.
        const ordered = [...names].sort();
        for (const [i, a] of ordered.entries()) for (const b of ordered.slice(i + 1)) {
            let state = bare;
            for (const order of [[a], [a, b], [a, b, a, b], [b, a], [b, a, b, a], [b], [], [a, b]]) {
                state = install(state, order);
                const expected = probes.map((_, i) => [...new Set(order)].flatMap(name => isolated[name][i]));
                assert.deepEqual(encode(state), expected, `${root}: ${order}`);
            }
        }
        console.log(JSON.stringify({root, doc, probes, isolated}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
