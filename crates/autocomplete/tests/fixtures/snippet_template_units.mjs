// node crates/autocomplete/tests/fixtures/snippet_template_units.mjs ARCHIVES
// ARCHIVES contains the local SHA-512 pins. No DOM, fetch, or source rewriting.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'usage: node snippet_template_units.mjs ARCHIVES');
const scratch = mkdtempSync(join(tmpdir(), 'snippet-template-units-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {acceptCompletion, autocompletion, completionStatus, hasNextSnippetField,
        hasPrevSnippetField, nextSnippetField, pickedCompletion, prevSnippetField,
        selectedCompletion, snippet, snippetCompletion, startCompletion} = await load('@codemirror/autocomplete');
    const {indentUnit} = await load('@codemirror/language');
    const {EditorSelection, EditorState, Text, Transaction} = await load('@codemirror/state');
    const {ViewPlugin, ViewUpdate} = await load('@codemirror/view');
    const units = text => text.split('').map(ch => ch.charCodeAt(0).toString(16)).join(',');
    const lines = doc => doc.toJSON().map(units).join('|');
    const selection = s => `${s.mainIndex}:${s.ranges.map(r => `${r.anchor},${r.head}`).join(';')}`;
    const row = (...values) => console.log(values.join('\t'));
    const cases = [
        ['literal', 'insert', '', '\ud800x\udc00|\ufffd|\ue000|😀'],
        ['linked-unit-names', 'pick', '',
            'L\udfff:${2:\ud800😀}/#{2:\udc00}/#{\ud800😀}|${\ud800}/#{\ud800}|${\ud801}|${\udc00}|${\ufffd}|${\ue000}|${😀}/#{😀}|${}|#{}'],
        ['default-lf', 'pick', '', '\n\t${1:\ud800\u2028}\u2029\r\n\t${2:😀}\n'],
        ['stored-separator', 'pick', '||', '\ud800${2:😁}\r\n\t${1:\udfff}||\r\t#{1:\ud801}\n${0}'],
        ['escapes', 'pick', '',
            '\\{\ud800\\} ${1:\udc00} \\} ${2:\ud801\\{😀\\}} / #{2:\ud801\\{😀\\}} ; ${0}'],
        ['inside-pair', 'pick', '', '\ud83d${1}\ude00/${2:🦀}${0}'],
        ['rescan-earlier-marker', 'pick', '', '$${}{\ud800}|${tail}'],
        ['numeric-field-identity', 'pick', '', '${9007199254740993:\ud800}/${9007199254740992:😀}|${0}/#{1000000000:\udfff}'],
    ];
    for (const [name, mode, sep, template] of cases) {
        const indent = '  ', from = 4, to = 5;
        const item = snippetCompletion(template, {label: 'x\ud800'});
        const completion = autocompletion({interactionDelay: 0, override: [() => ({
            from, to, options: [item], filter: false,
        })]});
        const extensions = [EditorState.allowMultipleSelections.of(true), indentUnit.of(indent)];
        if (sep) extensions.push(EditorState.lineSeparator.of(sep));
        if (mode === 'pick') extensions.push(completion);
        let state = EditorState.create({doc: Text.of(['  😀xTAIL\ud801', 'stored\n\r||\udfff']),
            selection: EditorSelection.single(9, 5), extensions});
        let plugin, tx;
        const view = {
            get state() { return state; },
            dispatch(spec) {
                tx = spec instanceof Transaction ? spec : state.update(spec);
                const update = ViewUpdate.create(view, tx.state, [tx]);
                state = tx.state;
                plugin?.update(update);
            },
        };
        row('case', name, mode, units(sep), units(indent), lines(state.doc), selection(state.selection),
            from, to, units(template));
        const snapshot = (command, handled) => row(command, Number(handled), Number(tx?.scrollIntoView ?? false),
            lines(state.doc), units(state.sliceDoc()), selection(state.selection),
            Number(hasNextSnippetField(state)), Number(hasPrevSnippetField(state)));
        if (mode === 'pick') {
            // Run the pinned completion plugin and feed it real ViewUpdates.
            // This opens a real ready list without creating a DOM or a tooltip.
            plugin = completion.find(ext => ext instanceof ViewPlugin).create(view);
            assert(startCompletion(view));
            for (let i = 0; i < 200 && completionStatus(state) === 'pending'; i++)
                await new Promise(resolve => setTimeout(resolve, 5));
            assert.equal(completionStatus(state), 'active');
            assert.equal(selectedCompletion(state), item);
            tx = undefined;
            assert(acceptCompletion(view));
            assert.equal(tx.annotation(pickedCompletion), item);
            assert(tx.isUserEvent('input.complete'));
        } else {
            snippet(template)(view, null, from, to);
            assert.equal(tx.annotation(pickedCompletion), undefined);
        }
        snapshot(mode, true);
        const run = (name, command) => {
            tx = undefined;
            const handled = command(view);
            assert.equal(handled, !!tx);
            snapshot(name, handled);
            return handled;
        };
        assert(!run('prev', prevSnippetField));
        if (run('next', nextSnippetField)) {
            run('prev', prevSnippetField);
            let steps = 0;
            while (run('next', nextSnippetField)) assert(++steps <= template.length);
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
