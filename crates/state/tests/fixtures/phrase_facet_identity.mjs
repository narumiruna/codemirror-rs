// Replay with node phrase_facet_identity.mjs ARCHIVE_ROOT.
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const archives = resolve(process.argv[2]);
realpathSync(join(archives, '@codemirror__state', 'state-6.7.6.tgz'));
realpathSync(join(archives, '@marijn__find-cluster-break', 'find-cluster-break-1.0.4.tgz'));
const root = mkdtempSync(join(tmpdir(), 'phrase-facet-identity-'));
try {
    const {Compartment, EditorState, Facet} = await pinnedModules(archives, root).load('@codemirror/state');
    const {phrases} = EditorState;
    const primary = {Open: 'Ouvrir'}, secondary = {Open: 'Öffnen'}, twin = {...primary};
    for (const mode of ['static', 'single', 'many']) {
        let computes = 0, reads = 0, previous;
        const observer = Facet.define().compute([phrases], state => {
            reads++;
            return state.facet(phrases).length;
        });
        function record(step, state) {
            const maps = state.facet(phrases);
            console.log(JSON.stringify({mode, step, computes, reads,
                same: previous ? previous === maps : null, phrase: state.phrase('Open'), count: maps.length}));
            previous = maps;
        }
        const compartment = new Compartment();
        const maps = (...entries) => entries.map(map => phrases.of(map));
        function readMap(state) {
            computes++;
            return state.doc.length < 3 ? primary : twin;
        }
        const provider = mode === 'static' ? compartment.of(maps(primary, secondary))
            : mode === 'single' ? phrases.compute(['doc'], readMap)
            : phrases.computeN(['doc'], state => [readMap(state), secondary]);
        let state = EditorState.create({doc: 'x', extensions: [observer, provider]});
        record('initial', state);
        if (mode === 'static') {
            for (const [step, entries] of [
                ['same maps', [primary, secondary]],
                ['reordered maps', [secondary, primary]],
                ['equal contents', [secondary, twin]],
                ['fewer maps', [secondary]],
                ['no maps', []],
            ]) {
                state = state.update({effects: compartment.reconfigure(maps(...entries))}).state;
                record(step, state);
            }
        } else {
            for (const step of ['same map', 'equal contents', 'same map again']) {
                state = state.update({changes: {from: state.doc.length, insert: 'x'}}).state;
                record(step, state);
            }
        }
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
