// node angular_empty_scripts.mjs <archive-root> > angular_empty_scripts.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';
import {projectInput, projectedOffsets} from './editor_line_offsets.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'angular-empty-scripts-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {angular} = await load('@codemirror/lang-angular');
    const {EditorState} = await load('@codemirror/state');
    const {foldable, getIndentation, indentUnit, syntaxTree} = await load('@codemirror/language');
    const {highlightTree, tags} = await load('@lezer/highlight');
    const tagNames = new Map();
    for (const [base, tag] of Object.entries(tags)) {
        if (typeof tag === 'function') continue;
        tagNames.set(tag, base);
        for (const [modifier, apply] of Object.entries(tags)) {
            if (typeof apply === 'function') tagNames.set(apply(tag), `${base}.${modifier}`);
        }
    }
    const highlighter = {style: list => list.map(tag => tagNames.get(tag)).filter(Boolean).join('+') || null};
    const create = input => EditorState.create({doc: input, extensions: [angular(), indentUnit.of('  ')]});
    function describe(name, input, state) {
        const {byteAt: at} = projectedOffsets(input);
        const tree = syntaxTree(state), nodes = [], highlights = [], folds = [], indents = [];
        const scripts = [];
        tree.iterate({enter: n => {
            nodes.push(`${n.name}:${at(n.from)}-${at(n.to)}`);
            if (n.name === 'SingleExpression' || n.name === 'Script') {
                scripts.push([n.name, at(n.from), at(n.to)]);
            }
        }});
        highlightTree(tree, highlighter, (from, to, style) => highlights.push([at(from), at(to), style]));
        for (let i = 1; i <= state.doc.lines; i++) {
            const line = state.doc.line(i), fold = foldable(state, line.from, line.to);
            folds.push(fold ? [at(fold.from), at(fold.to)] : null);
            indents.push(getIndentation(state, line.from));
        }
        return {name, input, nodes, highlights, folds, indents, scripts};
    }
    for (const [name, input, remove] of [
        ['expression', '<p [title]="" #ref=\'\'>{{}}</p>'],
        ['statement', '<p (click)=\'\' *ngIf="">Hi {{name}}</p>'],
        ['no directive name', '<p * = "" [ok]="x">Hi</p>'],
        ['no reference name or event name', '<p #="" (="" >Hi</p>'],
        ['unnamed bindings', '<p [="" [(="">Hi</p>'],
        ['missing binding closer', '<p [(model]="" (click="">Hi</p>'],
        ['missing last closer', '<p [label="">Hi</p>'],
        ['ordinary attribute interpolation', '<p data="{{}}" role="normal">{{}}</p>'],
        ['remove and restore expression', '舟\r\n<comp [title]="你好">\r\n  <b>text</b>\r\n</comp>', '你好'],
        ['remove and restore statement', '<comp\r\n  *ngIf=\'go("🧪")\'>\r\n  {{name}}\r\n</comp>', 'go("🧪")'],
    ]) {
        const state = create(input);
        const before = describe(name, input, state);
        if (remove) {
            const from = state.doc.toString().indexOf(remove);
            assert(from !== -1);
            const {byteAt} = projectedOffsets(input);
            const to = from + remove.length;
            const tx = state.update({changes: {from, to}});
            const after = projectInput(input, tx);
            const empty = describe(`${name} (empty)`, after, tx.state);
            assert.deepEqual(empty, describe(empty.name, after, create(after)));
            assert.deepEqual(describe(name, input, tx.state.update({changes: {from, insert: remove}}).state), before);
            before.edit = {range: [byteAt(from), byteAt(to)], empty};
        }
        console.log(JSON.stringify(before));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
