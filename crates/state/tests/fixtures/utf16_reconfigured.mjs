// node crates/state/tests/fixtures/utf16_reconfigured.mjs <archive-root>
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-unit-reconfigured.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {Compartment, EditorState, StateEffect, StateField, Text} = await load('@codemirror/state');
    for (const name of ['none', 'annotation-only', 'nonconfig-effect', 'edit', 'same-slot',
        'inactive-slot', 'replace-same-root', 'replace-and-edit', 'append-empty', 'filtered-effect',
        'extender-effect']) {
        const slot = new Compartment(), inactive = new Compartment(), custom = StateEffect.define();
        const original = [], installed = slot.of(original);
        let updates = 0;
        const field = StateField.define({create: () => 0, update: value => (++updates, value)});
        const extensions = [installed, field];
        if (name === 'filtered-effect') extensions.push(EditorState.transactionFilter.of(() => []));
        if (name === 'extender-effect') extensions.push(EditorState.transactionExtender.of(() => ({effects: StateEffect.appendConfig.of([])})));
        const start = EditorState.create({doc: Text.of(['\ud800x', 'y']), extensions});
        const tr = start.update({
            changes: name === 'edit' || name === 'replace-and-edit' ? {from: 1, to: 2, insert: 'z'} : undefined,
            userEvent: name === 'annotation-only' ? 'select' : undefined,
            effects: ({
                'nonconfig-effect': custom.of(null),
                'same-slot': slot.reconfigure(original),
                'inactive-slot': inactive.reconfigure([]),
                'replace-same-root': StateEffect.reconfigure.of(extensions),
                'replace-and-edit': StateEffect.reconfigure.of(extensions),
                'append-empty': StateEffect.appendConfig.of([]),
                'filtered-effect': slot.reconfigure([]),
            })[name],
        });
        const before = updates;
        const reconfigured = tr.reconfigured;
        const after = updates;
        tr.reconfigured;
        console.log(JSON.stringify({name, reconfigured, docChanged: tr.docChanged, updates: [before, after, updates],
            slotPresent: slot.get(tr.state) !== undefined, inactivePresent: inactive.get(tr.state) !== undefined}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
