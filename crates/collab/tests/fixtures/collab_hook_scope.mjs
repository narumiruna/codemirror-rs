// node crates/collab/tests/fixtures/collab_hook_scope.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const root = mkdtempSync(join(tmpdir(), 'collab-hook-scope.'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), root);
    assert.equal(pins.get('@codemirror/collab').version, '6.1.1');
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    const {EditorState, StateEffect, Text} = await load('@codemirror/state');
    const {collab, receiveUpdates, sendableUpdates, getSyncedVersion} = await load('@codemirror/collab');
    const mark = StateEffect.define();
    const source = 'é🦊x';
    const bound = tr => {
        try {
            tr.changes.apply(tr.startState.doc.append(Text.of(['!'])));
            return false;
        } catch (error) {
            assert.ok(error instanceof RangeError);
            return true;
        }
    };
    for (const name of ['raw edit', 'raw effect', 'replace edit', 'replace effect', 'unfiltered']) {
        const calls = [];
        const observe = (hook, tr) => calls.push(`${hook}:${bound(tr)}`);
        const spec = {
            changes: name === 'raw effect' ? undefined : {from: source.length, insert: '界'},
            effects: mark.of('draft'),
            userEvent: 'fixture',
            filter: name !== 'unfiltered',
        };
        let state = EditorState.create({doc: source, extensions: [
            collab({clientID: 'a', startVersion: 7, sharedEffects(tr) {
                observe('share', tr);
                return tr.effects.filter(effect => effect.is(mark));
            }}),
            EditorState.changeFilter.of(tr => { observe('change', tr); return true; }),
            EditorState.transactionFilter.of(tr => { observe('filter', tr); return tr; }),
            EditorState.transactionFilter.of(tr => {
                if (!tr.isUserEvent('fixture') || !name.startsWith('replace')) return tr;
                observe('replace', tr);
                const replacement = tr.startState.update({
                    changes: name === 'replace edit' ? {from: 0, to: 1, insert: 'λ'} : undefined,
                    effects: mark.of('replacement'),
                    filter: false,
                });
                // Native filters can construct a replacement without running hooks.
                // Compare only the hooks of the outer dispatch.
                assert.equal(calls.pop(), 'extend:true');
                return replacement;
            }),
            EditorState.transactionExtender.of(tr => {
                observe('extend', tr);
                return name === 'raw effect' && tr.isUserEvent('fixture')
                    ? {effects: mark.of(bound(tr) ? 'scoped' : 'unscoped')}
                    : null;
            }),
        ]});
        state = state.update(spec).state;
        const [update, ...rest] = sendableUpdates(state);
        assert.equal(rest.length, 0);
        const hooks = calls.splice(0).join(',');
        state = receiveUpdates(state, [update]).state;
        console.log([name, hooks, bound(update.origin), update.effects.map(e => e.value).join(','),
            state.doc.toString(), getSyncedVersion(state), sendableUpdates(state).length].join('\t'));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
