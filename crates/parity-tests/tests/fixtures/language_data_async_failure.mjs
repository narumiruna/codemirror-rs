// node crates/parity-tests/tests/fixtures/language_data_async_failure.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = realpathSync(mkdtempSync(join(tmpdir(), 'language-data-async-failure-')));
try {
    const modules = pinnedModules(resolve(process.argv[2]), root);
    const {LanguageDescription, LanguageSupport} = await modules.load('@codemirror/language');
    const {languages} = await modules.load('@codemirror/language-data');
    modules.install('@codemirror/lang-json'); // The catalog uses a dynamic import.
    const stock = LanguageDescription.matchFilename(languages, 'data.json');
    const initial = await stock.load();
    const replacement = new LanguageSupport(initial.language);
    const failure = Error('failed after waiting');
    let releaseFailure, releaseRetry;
    const failing = new Promise(resolve => { releaseFailure = resolve; });
    const succeeding = new Promise(resolve => { releaseRetry = resolve; });
    let calls = 0;
    const description = LanguageDescription.of({name: stock.name, support: initial, async load() {
        if (++calls === 1) {
            await failing;
            throw failure;
        }
        await succeeding;
        return replacement;
    }});
    const steps = [];
    const record = (step, facts) => steps.push({step, calls,
        support: description.support === initial ? 'initial' :
            description.support === replacement ? 'replacement' : null, ...facts});
    const rejects = promise => promise.then(() => false, error => error === failure);

    record('before');
    const first = description.load();
    const oldWaiter = description.load();
    record('pending', {joined: first === oldWaiter});
    releaseFailure();
    record('failed', {failed: await rejects(first)});
    const retry = description.load();
    const newWaiter = description.load();
    record('retry', {newAttempt: retry !== first, joined: retry === newWaiter});
    record('old waiter', {failed: await rejects(oldWaiter), retryKept: description.load() === retry});
    releaseRetry();
    const result = await retry;
    record('loaded', {sharedResult: result === await newWaiter, cached: description.load() === retry});

    assert.equal(result, replacement);
    const pins = ['@codemirror/language', '@codemirror/language-data', '@codemirror/lang-json']
        .map(name => {
            const {version, integrity} = modules.pins.get(name);
            return {name, version, integrity};
        });
    console.log(JSON.stringify({pins, steps}, null, 2));
} finally {
    rmSync(root, {recursive: true, force: true});
}
