// node crates/parity-tests/tests/fixtures/liquid_expression_recovery.mjs [archive-root]
// Missing archives are downloaded and checked against docs/codemirror-upstream.json.
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

// A query uses the position after its anchor. `explicit` defaults to false.
const cases = [
    ['documented arithmetic gap', '{{ 1 + 2 .foo }}', [['1 ', true], ['.fo'], ['.fo', true]], ['+', '>']],
    ['member before an unsupported operator', '舟😀\r\n{{ account["café"].ci @ other.title }}<b>ok</b>',
        [['.ci'], ['@ ', true], ['other.t'], ['other.t', true]]],
    ['recognized filter before an unsupported operator', '{{ account | trim: amount / more }}',
        [['tr'], ['amou'], ['/ ', true], ['more']], [' / more', '']],
    ['extra identifier after a valid expression', '{{ user.name extra }}', [['.nam'], [' extra', true]]],
    ['assignment keeps the nested expression', '{% assign r = account.title @ profile.title %}',
        [['account.t'], ['@ ', true], ['profile.t']], [' @ profile.title', '']],
    ['directive keeps the real end tag and following interpolation',
        '{% if account.title ? profile.title %}<b>yes</b>{% endif %}{{ forloop.index }}',
        [['account.t'], ['? ', true], ['index']]],
    ['unfinished interpolation gives outer HTML its suffix', '{{ name + <em id="test">text</em>',
        [['nam'], ['+ ', true], [' id', true]]],
    ['CRLF before the error and another interpolation after it',
        '{{ user.name\r\n    + extra\r\n}}\r\n<p>ok</p>\r\n{{user.name}}',
        [['user.n'], ['+ ', true], ['{{user.n']]],
    ['two independent recovery sites', '{{ name + value }}{{ account / other }}',
        [['name'], ['+ ', true], ['account'], ['/ ', true]]],
    ['missing member still stays inside Liquid', '{{ product. }}', [['product.', true]]],
    ['valid comparison can become invalid', '{{ account.title == other.name }}',
        [['account.t'], ['other.n'], ['other.n', true]], ['==', '+']],
];

const root = mkdtempSync(join(realpathSync(tmpdir()), 'cm-liquid-expression-recovery.'));
try {
    const {load, pins, installed} = pinnedModules(resolve(process.argv[2] ?? root), root);
    const {EditorState} = await load('@codemirror/state');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {syntaxTree} = await load('@codemirror/language');
    const {liquid} = await load('@codemirror/lang-liquid');
    const calls = [];
    let byteAt;
    const support = liquid({filters: [{label: 'custom-filter', type: 'function'}],
        properties(path, state, context) {
            assert.equal(state, context.state);
            calls.push([path, byteAt(context.pos), context.explicit]);
            return [{label: `member:${path.join('.')}`, type: 'property'}];
        }});
    const create = doc => EditorState.create({doc, extensions: support});
    console.log(JSON.stringify({packages: [...installed.keys()].sort().map(name => {
        const {version, integrity} = pins.get(name);
        return {name, version, integrity};
    })}));

    function inspect(state, source, anchors) {
        ({byteAt} = projectedOffsets(source));
        const nodes = [];
        syntaxTree(state).iterate({enter(node) { nodes.push([node.name, byteAt(node.from), byteAt(node.to)]); }});
        const text = state.doc.toString();
        const queries = anchors.filter(([anchor]) => text.includes(anchor)).map(([anchor, explicit = false]) => {
            const pos = text.indexOf(anchor) + anchor.length;
            calls.length = 0;
            const results = state.languageDataAt('autocomplete', pos, -1).map(complete => {
                const result = complete(new CompletionContext(state, pos, explicit));
                if (!result) return null;
                // Check the length and a sample, without repeating the full HTML tag catalog.
                return [byteAt(result.from), result.to == null ? null : byteAt(result.to),
                    result.options.length, result.options.slice(0, 5).map(o => [o.label, o.type ?? null])];
            });
            return {at: byteAt(pos), explicit, results, calls: calls.slice()};
        });
        return {nodes, queries};
    }

    for (const [name, source, queries, edit] of cases) {
        const initial = create(source);
        const before = inspect(initial, source, queries);
        const row = {name, source, before};
        if (edit) {
            const [remove, insert] = edit;
            const from = initial.doc.toString().indexOf(remove);
            assert(from >= 0);
            const to = from + remove.length;
            const transaction = initial.update({changes: {from, to, insert}});
            const updated = projectInput(source, transaction);
            const after = inspect(transaction.state, updated, queries);
            assert.deepEqual(after, inspect(create(updated), updated, queries));
            assert.deepEqual(before, inspect(initial, source, queries));
            const {byteAt} = projectedOffsets(source);
            row.edit = {from: byteAt(from), to: byteAt(to), insert, after};
        }
        console.log(JSON.stringify(row));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
