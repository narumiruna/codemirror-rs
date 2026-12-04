// node crates/parity-tests/tests/fixtures/language_data_catalog_lookup.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'language-data-lookup.'));
try {
    const {install, load} = pinnedModules(resolve(process.argv[2]), root);
    const {LanguageDescription} = await load('@codemirror/language');
    const {languages} = await load('@codemirror/language-data');
    install('@codemirror/legacy-modes');
    install('@codemirror/lang-json');
    install('@codemirror/lang-wast');
    const {matchFilename, matchLanguageName} = LanguageDescription;
    const entry = name => {
        const description = languages.find(d => d.name === name);
        assert.ok(description, name);
        return description;
    };
    const emit = row => console.log(JSON.stringify(row));
    for (const [order, query, expected] of [
        [null, 'sample.m', 'Mathematica'],
        [['Octave', 'Mathematica'], 'sample.m', 'Octave'],
        [['Mathematica', 'Octave'], 'sample.m', 'Mathematica'],
        [['Octave'], 'sample.M', null],
        [['Octave', 'Python'], 'BUILD', 'Python'],
    ]) {
        const found = matchFilename(order?.map(entry) ?? languages, query);
        assert.equal(found, expected === null ? null : entry(expected));
        emit({case: 'filename', order, query, match: found?.name ?? null});
    }
    for (const [order, query, fuzzy, expected] of [
        [['JSON', 'JSON-LD'], 'JsOnLd', true, 'JSON-LD'],
        [['Java', 'JavaScript'], 'JaVaScRiPt', true, 'JavaScript'],
        [['Java', 'JavaScript'], 'source JavaScript', false, null],
        [['Java', 'JavaScript'], 'source JavaScript', true, 'Java'],
        [['JavaScript', 'Java'], 'source JavaScript', true, 'JavaScript'],
    ]) {
        const found = matchLanguageName(order.map(entry), query, fuzzy);
        assert.equal(found, expected === null ? null : entry(expected));
        emit({case: 'name', order, query, fuzzy, match: found?.name ?? null});
    }

    // `loading` is the attempt slot in the pinned LanguageDescription.
    const cold = d => d.loading === null && d.support === undefined;
    for (const [order, query, alias] of [
        [['Octave', 'Mathematica'], 'sample.m', 'oCtAvE'],
        [['JSON', 'JSON-LD'], 'sample.json', 'jSoN5'],
    ]) {
        const catalog = order.map(entry);
        const [expected, other] = catalog;
        const winner = matchFilename(catalog, query);
        const byAlias = matchLanguageName(catalog, alias, false);
        assert.equal(winner, expected);
        assert.equal(byAlias, expected);
        const coldAfterLookup = catalog.every(cold);
        let first = winner.load();
        const joined = byAlias.load();
        const sameAttempt = first === joined;
        // Release the first reference, not a cancellation of the JS promise.
        first = null;
        const pendingAfterDrop = winner.loading === joined && winner.support === undefined;
        const loaded = await joined;
        const cached = winner.load();
        const sameCachedAttempt = cached === joined;
        const sameCachedSupport = await cached === loaded && byAlias.support === loaded;
        const otherCold = cold(other);
        assert.ok(coldAfterLookup && sameAttempt && pendingAfterDrop && sameCachedAttempt
            && sameCachedSupport && otherCold);
        emit({case: 'load', order, query, alias, trace: {coldAfterLookup, sameAttempt,
            pendingAfterDrop, sameCachedAttempt, sameCachedSupport, otherCold}});
    }

    const wasm = entry('WebAssembly');
    const {language} = await wasm.load();
    const parserName = language.name;
    assert.equal(parserName, 'wast');
    assert.equal(matchFilename([wasm], `example.${parserName}`), wasm);
    const exact = matchLanguageName(languages, parserName, false)?.name ?? null;
    const fuzzy = matchLanguageName(languages, parserName, true)?.name ?? null;
    assert.equal(exact, null);
    assert.equal(fuzzy, null);
    emit({case: 'loadedParser', parserName, exact, fuzzy});
} finally {
    rmSync(root, {recursive: true, force: true});
}
