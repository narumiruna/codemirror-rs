// node crates/parity-tests/tests/fixtures/language_data_filename_regexp.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync, symlinkSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const root = mkdtempSync(join(tmpdir(), 'language-data-filename-regexp-'));
const path = process.env.PATH;
try {
    symlinkSync('/usr/bin/tar', join(root, 'tar'));
    symlinkSync('/usr/bin/gzip', join(root, 'gzip'));
    process.env.PATH = root; // No download fallback.
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {LanguageDescription} = await load('@codemirror/language');
    const {languages} = await load('@codemirror/language-data');
    const json = LanguageDescription.matchLanguageName(languages, 'JSON', false);
    const shared = /^🦀-cfg\.json$/g;
    const patterns = [shared, new RegExp(shared), /cfg(?=\.json$)/y, /^(?=🦀)/gu, /^🦀-cfg\.json$/i];
    const custom = (name, filename) => LanguageDescription.of({name, filename, support: {}});
    const descriptions = [json, custom('Primary', shared), custom('Shadow', shared),
        ...patterns.slice(1).map((pattern, i) => custom(['Independent', 'Sticky', 'Empty', 'Plain'][i], pattern))];
    const filename = '🦀-cfg.json';
    const probe = (entries, file = filename, set = null) => {
        if (set) patterns[set[0]].lastIndex = set[1];
        const match = LanguageDescription.matchFilename(entries.map(id => descriptions[id]), file);
        console.log(JSON.stringify({entries, file, set, match: match?.name ?? null,
            lastIndex: patterns.map(pattern => pattern.lastIndex)}));
    };
    probe([0, 1, 2]); // A pattern beats the earlier JSON extension.
    probe([0, 1, 2]); // Primary resets shared state; Shadow then wins.
    probe([0, 3, 2]); // Same source and flags, but independent state.
    probe([0, 1]);    // Global failure resets and reaches JSON.
    probe([0, 1]);
    probe([0, 1], 'other.json');
    probe([0, 1], 'unknown', [0, 1]);
    probe([0, 4]);    // Sticky cannot scan forward from index zero.
    probe([0, 4], filename, [2, 3]); // Index 3 in UTF-16, after `🦀-`.
    probe([0, 4]);
    probe([0, 5]);    // An empty successful RegExp.test does not advance lastIndex.
    probe([0, 5]);
    probe([0, 5], filename, [3, 2]);
    probe([0, 6], '🦀-CFG.JSON', [4, 99]); // Stateless ignores, but does not reset, lastIndex.
    probe([0, 6], 'other.json');
} finally {
    process.env.PATH = path;
    rmSync(root, {recursive: true, force: true});
}
