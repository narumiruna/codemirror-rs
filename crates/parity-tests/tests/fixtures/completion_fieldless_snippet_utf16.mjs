// node crates/parity-tests/tests/fixtures/completion_fieldless_snippet_utf16.mjs <local pinned archives>
import assert from 'node:assert/strict';
import {appendFileSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {fileURLToPath} from 'node:url';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'completion-fieldless-snippet-pins-'));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
const emit = row => console.log(JSON.stringify(row));
try {
    const ac = '@codemirror/autocomplete';
    const pins = pinnedModules(process.argv[2], scratch, {offline: true});
    const pin = pins.pins.get(ac);
    assert.equal(pin.version, '6.20.4');
    appendFileSync(fileURLToPath(pins.install(ac).url), '\nexport {completionPlugin, commitCharacters};\n');
    emit({package: `${ac}@${pin.version}`, integrity: pin.integrity});
    await capture(await pins.load(ac), await pins.load('@codemirror/state'));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}

async function capture({acceptCompletion, autocompletion, commitCharacters, completionPlugin,
    completionStatus, currentCompletions, pickedCompletion, selectedCompletion, snippetCompletion,
    startCompletion}, {EditorState, Transaction}) {
    const doc = '😀\udc00x\udc01q', key = '\udc02';
    for (const [from, template] of [[4, ''], [3, '\ud801\n\udc03']]) {
        for (const route of ['commit', 'enter']) {
            const item = snippetCompletion(template, {label: '\ud801snippet'});
            const other = {label: '\udc01other'};
            const primary = () => ({from, to: 4, options: [item], filter: false, commitCharacters: [key]});
            const secondary = () => ({from: 1, to: 2, options: [other], filter: false});
            const view = {
                state: EditorState.create({doc, selection: {anchor: 4}, extensions: [
                    autocompletion({override: [primary, secondary], interactionDelay: 0}),
                ]}),
                dispatch(spec) {
                    this.last = spec instanceof Transaction ? spec : this.state.update(spec);
                    this.state = this.last.state;
                },
            };
            const plugin = completionPlugin.create(view);
            assert.ok(startCompletion(view));
            // Run the scheduled query phase; no layout or browser input is needed.
            plugin.startUpdate();
            await Promise.resolve();
            assert.equal(selectedCompletion(view.state), item);
            const handled = route === 'commit'
                ? commitCharacters.inner.domEventHandlers.keydown({key}, view)
                : acceptCompletion(view);
            assert.equal(handled, route === 'enter');
            assert.equal(view.last.annotation(pickedCompletion), item);
            assert.ok(view.last.isUserEvent('input.complete'));
            emit({route, handled, from, key: units(key), template: units(template), doc: units(view.state.sliceDoc()),
                head: view.state.selection.main.head, docChanged: view.last.docChanged,
                selectionSet: !!view.last.selection, status: completionStatus(view.state),
                rows: currentCompletions(view.state).map(row => units(row.label))});
        }
    }
}
