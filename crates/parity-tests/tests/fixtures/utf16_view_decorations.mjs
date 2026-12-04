// node crates/parity-tests/tests/fixtures/utf16_view_decorations.mjs <archive-root>
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-unit-decorations.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {ChangeSet, Text} = await load('@codemirror/state');
    const {Decoration, WidgetType} = await load('@codemirror/view');
    const units = s => Array.from({length: s.length}, (_, pos) => s.charCodeAt(pos));
    const raw = doc => doc.toJSON().map(units);
    class Label extends WidgetType {
        constructor(label) { super(); this.label = label; }
        eq(other) { return this.label === other.label; }
    }
    function make({kind, label, from, to, ...options}) {
        const decoration = kind === 'mark' ? Decoration.mark({...options, class: label})
            : kind === 'line' ? Decoration.line({class: label})
            : kind === 'widget' ? Decoration.widget({...options, widget: new Label(label)})
            : Decoration.replace({...options, widget: label ? new Label(label) : undefined});
        return decoration.range(from, to);
    }
    function inspect(set) {
        const out = [];
        for (let cursor = set.iter(); cursor.value; cursor.next()) {
            const value = cursor.value;
            out.push([value.spec.class ?? value.widget?.label ?? 'hidden', cursor.from, cursor.to,
                value.startSide, value.endSide, value.mapMode, value.point]);
        }
        return out;
    }
    const data = [
        {kind: 'widget', label: 'block-after', from: 2, to: 2, side: 1, block: true},
        {kind: 'widget', label: 'inline-clamped', from: 2, to: 2, side: -20000},
        {kind: 'widget', label: 'inline-after', from: 2, to: 2, side: 50000},
        {kind: 'widget', label: 'mixed-before', from: 2, to: 2, side: -2, block: true, inlineOrder: true},
        {kind: 'line', label: 'line', from: 2, to: 2},
        {kind: 'widget', label: 'block-before', from: 2, to: 2, block: true},
        {kind: 'mark', label: 'plain', from: 1, to: 3},
        {kind: 'mark', label: 'inclusive-half', from: 2, to: 3, inclusiveStart: true, inclusiveEnd: true},
        {kind: 'replace', label: 'inline-replace', from: 2, to: 6},
        {kind: 'replace', label: 'empty-replace', from: 3, to: 3, inclusive: true},
        {kind: 'replace', label: 'block-replace', from: 2, to: 9, block: true},
        {kind: 'replace', label: 'one-edge', from: 2, to: 6, inclusiveEnd: true},
        {kind: 'replace', from: 6, to: 10},
    ];
    const doc = Text.of(['a😀z\r\n', '\ud800x', '', '\udc00q']);
    const set = Decoration.set(data.map(make), true);
    const edits = [
        [{from: 2, insert: Text.of(['\udc00\n', ''])}],
        [{from: 1, to: 2, insert: 'w'}],
        [{from: 2, to: 3, insert: '\ud800'}],
        [{from: 1, to: 5}],
        [{from: 2, insert: 'x'}, {from: 6, insert: 'y'}, {from: 9, to: 10}],
        [{from: 0, to: doc.length}],
    ].map(spec => {
        const changes = ChangeSet.of(spec, doc.length);
        return {changes: JSON.stringify(changes.toJSON()), lines: raw(changes.apply(doc)), mapped: inspect(set.map(changes.desc))};
    });
    console.log(JSON.stringify({lines: raw(doc), data, ranges: inspect(set), edits}));
} finally {
    rmSync(root, {recursive: true, force: true});
}
