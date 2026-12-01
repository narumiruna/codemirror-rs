// node crates/parity-tests/tests/fixtures/collab_origin_timestamp.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const root = mkdtempSync(join(realpathSync(tmpdir()), 'collab-origin-timestamp.'));
const realNow = Date.now;
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), root);
    assert.equal(pins.get('@codemirror/collab').version, '6.1.1');
    assert.equal(pins.get('@codemirror/state').version, '6.7.6');
    const {EditorState, StateEffect, StateField, Transaction} = await load('@codemirror/state');
    const {collab, getSyncedVersion, receiveUpdates, sendableUpdates} = await load('@codemirror/collab');
    const request = StateEffect.define();
    const mapMark = (mark, changes) => ({...mark, pos: changes.mapPos(mark.pos, 1)});
    const mark = StateEffect.define({map: mapMark});
    const markers = StateField.define({create: () => [], update: (previous, tr) => [
        ...previous.map(item => mapMark(item, tr.changes)),
        ...tr.effects.filter(effect => effect.is(mark)).map(effect => effect.value),
    ]});
    const sharedEffects = tr => tr.effects.filter(effect => effect.is(request)).flatMap(({value}) => {
        const time = tr.annotation(Transaction.time);
        return time == null ? [] : [mark.of({...value, time})];
    });
    let now = 1_700_000_000_000;
    const automaticTime = now;
    const explicitTime = 19;
    Date.now = () => now;
    const source = 'é🦊x';
    const create = (clientID, effects) => EditorState.create({doc: source, selection: {anchor: source.length},
        extensions: [collab({clientID, startVersion: 7, sharedEffects: effects}), markers]});
    let sender = create('a', sharedEffects);
    let peer = create('b', () => []);
    const timeLabel = time => {
        assert.ok(time === automaticTime || time === explicitTime, `unexpected timestamp ${time}`);
        return time === automaticTime ? 'auto' : time;
    };
    const show = ({label, pos, time}) => [label, pos, timeLabel(time)];
    const origins = new Map();
    const snapshot = state => ({text: state.doc.toString(), cursor: state.selection.main.head,
        version: getSyncedVersion(state), marks: state.field(markers).map(show),
        pending: sendableUpdates(state).map(({changes, effects, origin}) => {
            const time = origin.annotation(Transaction.time);
            for (const effect of effects) assert.equal(effect.value.time, time);
            assert.equal(origin, origins.get(time) ?? origin);
            origins.set(time, origin);
            return [changes.toJSON(), timeLabel(time), effects.map(effect => show(effect.value))];
        }),
    });
    const output = name => console.log(JSON.stringify({name, sender: snapshot(sender), peer: snapshot(peer)}));

    sender = sender.update({effects: request.of({label: 'automatic', pos: 3})}).state;
    output('automatic effect');
    now += 100;
    sender = sender.update({changes: {from: 4, insert: '!'}, selection: {anchor: 5},
        annotations: Transaction.time.of(explicitTime), effects: request.of({label: 'explicit', pos: 5})}).state;
    output('explicit edit');
    const remote = {clientID: 'c', changes: peer.changes({from: 0, insert: 'β'}), effects: []};
    sender = receiveUpdates(sender, [remote]).state;
    peer = receiveUpdates(peer, [remote]).state;
    output('peer edit');
    const echoes = sendableUpdates(sender);
    sender = receiveUpdates(sender, echoes).state;
    peer = receiveUpdates(peer, echoes).state;
    assert.deepEqual(peer.field(markers).map(({time}) => time), [automaticTime, explicitTime]);
    output('publish and acknowledge');
} finally {
    Date.now = realNow;
    rmSync(root, {recursive: true, force: true});
}
