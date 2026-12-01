// node angular_missing_attribute_value.mjs <archive-root> > angular_missing_attribute_value.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectInput, projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'angular-missing-attribute-value-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {angular} = await load('@codemirror/lang-angular');
    const {EditorState} = await load('@codemirror/state');
    const {foldable, getIndentation, indentUnit, syntaxTree} = await load('@codemirror/language');
    const {highlightTree, tags} = await load('@lezer/highlight');
    const names = new Map(Object.entries(tags).filter(([, tag]) => typeof tag !== 'function').map(([name, tag]) => [tag, name]));
    names.set(tags.special(tags.attributeName), 'attributeName.special');
    names.set(tags.function(tags.variableName), 'variableName.function');
    const style = list => list.map(tag => names.get(tag)).filter(Boolean).join('+') || null;
    const create = doc => EditorState.create({doc, extensions: [angular(), indentUnit.of('  ')]});

    function snapshot(name, input, state) {
        const {byteAt: at} = projectedOffsets(input);
        const tree = syntaxTree(state), nodes = [], highlights = [], folds = [], indents = [];
        tree.iterate({enter: node => nodes.push(`${node.name}:${at(node.from)}-${at(node.to)}`)});
        highlightTree(tree, {style}, (from, to, tag) => highlights.push([at(from), at(to), tag]));
        for (let i = 1; i <= state.doc.lines; i++) {
            const line = state.doc.line(i), fold = foldable(state, line.from, line.to);
            folds.push(fold ? [at(fold.from), at(fold.to)] : null);
            indents.push(getIndentation(state, line.from));
        }
        return {name, input, nodes, highlights, folds, indents};
    }

    for (const [name, left, value, right] of [
        ['property', '舟 🦀\r\n<comp [title]=', '"名前"', '>\r\n  Hi {{who}}\r\n</comp>'],
        ['two-way binding', '<comp [(model)] \t= ', "'current'", ' >{{who}}</comp>'],
        ['event', '<comp (click)=', '"go()"', '>Hi {{who}}</comp>'],
        ['directive', "<comp\r\n  *ngIf\t=", "'go()'", '\r\n  >Hi {{who}}</comp>'],
        ['reference', '<comp #ref= ', '"x"', ' >Hi {{who}}</comp>'],
    ]) {
        const input = left + value + right;
        const state = create(input);
        const before = snapshot(name, input, state);
        const from = projectedOffsets(left).units, to = from + value.length;
        const update = state.update({changes: {from, to}});
        const broken = left + right;
        assert.equal(projectInput(input, update), broken);
        const after = snapshot(name, broken, update.state);
        assert.deepEqual(after, snapshot(name, broken, create(broken)));
        const restore = update.state.update({changes: {from, insert: value}});
        assert.equal(projectInput(broken, restore), input);
        assert.deepEqual(before, snapshot(name, input, restore.state));
        console.log(JSON.stringify({at: Buffer.byteLength(left), value, before, after}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
