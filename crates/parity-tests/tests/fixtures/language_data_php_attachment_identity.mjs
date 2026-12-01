// node crates/parity-tests/tests/fixtures/language_data_php_attachment_identity.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3);
const root = mkdtempSync(join(tmpdir(), 'catalog-php-identity-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {languages} = await load('@codemirror/language-data');
    const {LanguageDescription, syntaxTree} = await load('@codemirror/language');
    const {Compartment, EditorState} = await load('@codemirror/state');
    const {php, phpLanguage} = await load('@codemirror/lang-php');
    const entry = LanguageDescription.matchLanguageName(languages, 'php', false);
    const byFile = LanguageDescription.matchFilename(languages, 'example.phtml');
    assert.equal(byFile, entry);
    const pending = entry.load();
    assert.equal(byFile.load(), pending);
    const stock = await pending;
    const bundles = new Map([
        ['stock', stock],
        ['default-a', php()],
        ['default-b', php()],
        ['bare', phpLanguage],
        ['no-base-a', php({baseLanguage: null})],
        ['no-base-b', php({baseLanguage: null})],
    ]);
    const steps = [
        ['install stock', ['stock']],
        ['repeat stock', ['stock', 'stock']],
        ['switch to a fresh default', ['default-a']],
        ['add the inactive stock bundle', ['default-a', 'stock']],
        ['switch to stock', ['stock', 'default-a']],
        ['install both fresh defaults', ['default-a', 'default-b']],
        ['switch between fresh defaults', ['default-b', 'default-a']],
        ['remove the inactive default', ['default-b']],
        ['switch to the bare parser', ['bare']],
        ['switch to a fresh unmounted parser', ['no-base-a']],
        ['repeat the unmounted parser', ['no-base-a', 'no-base-a']],
        ['add another unmounted parser', ['no-base-a', 'no-base-b']],
        ['switch between unmounted parsers', ['no-base-b']],
        ['detach', []],
        ['restore stock', ['stock']],
        ['edit under restored stock', ['stock'], [12, 13, 'value']],
    ];
    const source = '<?php echo $x; ?><main>ok</main>';
    const slot = new Compartment();
    let state = EditorState.create({doc: source, extensions: slot.of([])});
    const retained = state;
    for (const [step, ids, edit] of steps) {
        const before = syntaxTree(state);
        state = state.update({
            effects: slot.reconfigure(ids.map(id => bundles.get(id))),
            changes: edit && {from: edit[0], to: edit[1], insert: edit[2]},
        }).state;
        const doc = state.doc.toString();
        const tree = syntaxTree(state);
        const atHtml = doc.indexOf('<main') + 3;
        console.log(JSON.stringify({step, ids, ...(edit && {edit}), doc,
            reused: tree === before, root: ids.length ? tree.type.name : null,
            words: state.languageDataAt('wordChars', 8),
            htmlSources: state.languageDataAt('autocomplete', atHtml).length}));
    }
    assert.equal(retained.doc.toString(), source);
} finally {
    rmSync(root, {recursive: true, force: true});
}
