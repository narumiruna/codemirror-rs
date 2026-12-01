// node crates/parity-tests/tests/fixtures/collab_local_effect_hooks.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const root = mkdtempSync(join(tmpdir(), 'collab-local-effect-hooks.'));
const realNow = Date.now;
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), root);
    assert.equal(pins.get('@codemirror/collab').version, '6.1.1');
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    const {collab, getSyncedVersion, receiveUpdates, sendableUpdates} = await load('@codemirror/collab');
    const {EditorState, StateEffect, Text, Transaction} = await load('@codemirror/state');
    const source = 'é🦊\r\nx\ry';
    const startVersion = 7;
    const automatic = 1_700_000_000_000;
    const fallback = 19;
    Date.now = () => automatic;
    const time = tr => tr.annotation(Transaction.time);
    const label = value => value === automatic ? 'auto' : value;
    const bytes = (doc, pos) => {
        const text = doc.toString();
        assert.ok(Number.isInteger(pos) && pos >= 0 && pos <= text.length, 'position outside document');
        assert.ok(!/^[\uDC00-\uDFFF]$/u.test(text[pos] ?? ''), 'position splits a scalar');
        return Buffer.byteLength(text.slice(0, pos));
    };
    const mark = StateEffect.define({map: ([name, pos, at], changes) => [name, changes.mapPos(pos, 1), at]});
    const show = (effects, doc) => effects.filter(effect => effect.is(mark))
        .map(({value: [name, pos, at]}) => [name, bytes(doc, pos), label(at)]);
    let hooks = [];
    const note = tr => { if (tr.isUserEvent('input')) hooks.push(time(tr)); };
    let sender = EditorState.create({doc: Text.of(source.split('\n')), extensions: [
        collab({clientID: 'a', startVersion, sharedEffects: tr => tr.effects.filter(effect => effect.is(mark))}),
        EditorState.changeFilter.of(tr => { note(tr); return true; }),
        EditorState.transactionFilter.of(tr => { note(tr); return tr; }),
        EditorState.transactionExtender.of(tr => {
            note(tr);
            if (!tr.isUserEvent('input')) return null;
            return {effects: mark.of([tr.annotation(Transaction.userEvent), tr.newSelection.main.head, time(tr)]),
                annotations: Transaction.time.of(fallback)};
        }),
    ]});
    let peer = EditorState.create({doc: sender.doc, extensions: collab({clientID: 'b', startVersion})});
    const snapshot = (name, delivered = []) => {
        let doc = peer.doc;
        const pending = sendableUpdates(sender).map(({changes, effects, origin, clientID}) => {
            const edits = [];
            changes.iterChanges((from, to, _fromB, _toB, insert) =>
                edits.push([bytes(doc, from), bytes(doc, to), insert.toString()]), true);
            doc = changes.apply(doc);
            assert.equal(effects[0].value[2], time(origin));
            return {clientID, edits, time: label(time(origin)), effects: show(effects, doc)};
        });
        assert.equal(doc.toString(), sender.doc.toString());
        console.log(JSON.stringify({name, hooks: hooks.map(label), text: sender.doc.toString(),
            selection: bytes(sender.doc, sender.selection.main.head), version: getSyncedVersion(sender), pending, delivered}));
        hooks = [];
    };

    sender = sender.update({selection: {anchor: 3}, userEvent: 'input.mark'}).state;
    assert.deepEqual(hooks, [automatic, automatic, automatic]);
    snapshot('automatic effect');
    sender = sender.update({changes: {from: 5, to: 6, insert: 'λ'}, selection: {anchor: 6},
        userEvent: 'input.replace', annotations: Transaction.time.of(0)}).state;
    assert.deepEqual(hooks, [0, 0, 0]);
    snapshot('explicit zero');

    const prefix = {clientID: 'c', changes: peer.changes({from: 0, insert: '😀'})};
    sender = receiveUpdates(sender, [prefix]).state;
    peer = receiveUpdates(peer, [prefix]).state;
    snapshot('peer prefix');
    const echoes = sendableUpdates(sender);
    sender = receiveUpdates(sender, echoes).state;
    const delivery = receiveUpdates(peer, echoes);
    peer = delivery.state;
    snapshot('exact echoes', show(delivery.effects, peer.doc));
} finally {
    Date.now = realNow;
    rmSync(root, {recursive: true, force: true});
}
