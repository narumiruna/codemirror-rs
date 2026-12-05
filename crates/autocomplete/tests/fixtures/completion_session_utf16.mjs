// Run: node completion_session_utf16.mjs <archive directory> <pin manifest>
// Print a transcript from the pinned ready-result engine without a DOM or timers.
import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {createHash} from 'node:crypto';
import {appendFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {pathToFileURL} from 'node:url';

const [archives, manifestPath] = process.argv.slice(2);
const manifest = JSON.parse(readFileSync(manifestPath));
const pins = new Map([...manifest.packages, ...manifest.referenceDependencies, ...manifest.runtimeDependencies]
    .map(pin => [pin.name, pin]));
const root = mkdtempSync(join(tmpdir(), 'completion-session-pins-'));
const installed = new Map();
function install(name) {
    if (installed.has(name)) return installed.get(name);
    const pin = pins.get(name);
    assert.ok(pin, `missing pin: ${name}`);
    const archive = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${pin.version}.tgz`);
    assert.equal('sha512-' + createHash('sha512').update(readFileSync(archive)).digest('base64'), pin.integrity, name);
    const dir = join(root, 'node_modules', name);
    mkdirSync(dir, {recursive: true});
    execFileSync('tar', ['-xf', archive, '--strip-components=1', '-C', dir]);
    const pkg = JSON.parse(readFileSync(join(dir, 'package.json')));
    assert.equal(pkg.name, name);
    assert.equal(pkg.version, pin.version);
    installed.set(name, dir);
    for (const dep of Object.keys(pkg.dependencies ?? {})) install(dep);
    return dir;
}

try {
    const autocomplete = '@codemirror/autocomplete', state = '@codemirror/state';
    for (const [name, version] of [[autocomplete, '6.20.4'], [state, '6.7.6']]) {
        assert.equal(pins.get(name).version, version);
        console.log(`# ${name} ${version} ${pins.get(name).integrity}`);
    }
    const entry = join(install(autocomplete), 'dist/index.js');
    // Expose only the private entry points for injecting already-ready results and observing rows.
    appendFileSync(entry, '\nexport {ActiveResult, completionConfig, completionState, setActiveEffect};\n');
    const api = await import(pathToFileURL(entry));
    const {EditorState, Text} = await import(pathToFileURL(join(install(state), 'dist/index.js')));
    run(api, EditorState, Text);
} finally {
    rmSync(root, {recursive: true, force: true});
}

function run({ActiveResult, completionConfig, completionState, setActiveEffect, pickedCompletion,
    moveCompletionSelection, acceptCompletion, closeCompletion}, EditorState, Text) {
    const separator = '\ud800|';
    const query = '\ude00' + separator + '\udc00';
    const exact = {label: query, apply: 'I' + separator + 'J\n\ud801'};
    const raw = {label: '\n\ud83d'};
    const prefix = {label: query + '!', displayLabel: 'alias'};
    const flat = {label: '\ude00\n\udc00'};
    const priority = {...exact, boost: 1};
    const crossing = () => null, literal = () => null;
    const result = (...options) => new ActiveResult(crossing, true, 2, {options}, 2, 5);
    const active = [result(exact, prefix, flat),
        new ActiveResult(literal, true, 0, {options: [raw]}, 0, 2)];
    const refreshed = [result(priority, exact, prefix, flat), active[1]];
    const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i).toString(16)).join(',');
    const emit = (name, ...fields) => console.log([name, ...fields].join('\t'));
    let tr;
    const view = {
        state: null,
        dispatch(spec) {
            tr = this.state.update(spec);
            this.state = tr.state;
        },
    };
    const start = (selectOnOpen, readOnly = false) => {
        view.state = EditorState.create({
            doc: Text.of(['\n\ud83d\ude00', '\udc00', 'z']),
            selection: {anchor: 5},
            extensions: [completionState, EditorState.lineSeparator.of(separator), EditorState.readOnly.of(readOnly),
                completionConfig.of({selectOnOpen, interactionDelay: 0, filterStrict: true,
                    compareCompletions: () => 0, override: [crossing, literal]})],
        });
    };
    const publish = results => view.dispatch({effects: setActiveEffect.of(results)});
    const next = () => moveCompletionSelection(true)(view);
    const prev = () => moveCompletionSelection(false)(view);
    const show = name => {
        const open = view.state.field(completionState).open;
        emit(name, open?.selected ?? -1, ...(open?.options ?? []).map(row => {
            const {from, to} = active.find(a => a.source === row.source);
            return [units(row.completion.label), `${from}:${to}`, row.score, row.match.join(',') || '-'].join('/');
        }));
    };
    start(true);
    emit('queries', units(view.state.sliceDoc(2, 5)), units(view.state.sliceDoc(0, 2)));
    publish(active);
    show('open');
    publish(refreshed);
    show('refresh-default');
    publish(active);
    assert.ok(next());
    show('next');
    publish(refreshed);
    show('refresh-keep');
    publish(active);
    show('refresh-return');
    assert.ok(prev());
    show('previous');
    assert.ok(prev());
    show('previous-wrap');
    assert.ok(next());
    show('next-wrap');
    assert.ok(acceptCompletion(view));
    const picked = tr.annotation(pickedCompletion);
    emit('pick', tr.newDoc.toJSON().map(units).join(';'), tr.newSelection.main.head,
        units(picked.label), units(picked.apply), tr.annotation(tr.constructor.userEvent), Number(tr.scrollIntoView));

    start(false);
    publish(active);
    show('unselected');
    emit('unselected-pick', Number(acceptCompletion(view)));
    assert.ok(prev());
    show('unselected-previous');
    emit('close', Number(closeCompletion(view)), Number(closeCompletion(view)),
        Number(next()), Number(acceptCompletion(view)));
    start(true, true);
    publish(active);
    emit('read-only', Number(acceptCompletion(view)));
}
