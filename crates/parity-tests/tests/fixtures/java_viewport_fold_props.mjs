// Replay configured Java fold rows from SHA-512-verified npm archives.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'java-viewport-fold-props.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {javaLanguage} = await load('@codemirror/lang-java');
    const {EditorState, Text} = await load('@codemirror/state');
    const {foldable, foldInside, foldNodeProp, foldService, forceParsing} = await load('@codemirror/language');
    const source = 'class Café { // 😀\rtext\r\n    /* first note\r\n       second note */\n    void run() {\r\n      next();\r\n    }\r\n}';
    const editFrom = source.indexOf('😀'), editTo = editFrom + '😀'.length;
    const insert = '猫🦀';
    const edited = source.slice(0, editFrom) + insert + source.slice(editTo);
    const edit = [Buffer.byteLength(source.slice(0, editFrom)), Buffer.byteLength(source.slice(0, editTo)), insert];
    function capture(state, bytes) {
        const {units, byteAt} = projectedOffsets(bytes);
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, units, 5000));
        const lines = [];
        for (let index = 1; index <= view.state.doc.lines; index++) {
            const {from, to} = view.state.doc.line(index);
            const fold = foldable(view.state, from, to);
            lines.push([byteAt(from), byteAt(to), fold ? [byteAt(fold.from), byteAt(fold.to)] : null]);
        }
        return lines;
    }
    for (const mode of ['stock', 'replace', 'remove', 'service']) {
        const props = [];
        if (mode === 'replace') props.push(foldNodeProp.add({ClassBody(node, state) {
            assert.equal(state.sliceDoc(node.from, node.from + 1), '{');
            assert.equal(state.sliceDoc(node.to - 1, node.to), '}');
            const inner = foldInside(node);
            return {from: inner.from - 1, to: inner.to + 1};
        }}));
        if (mode === 'remove') props.push(foldNodeProp.add({ClassBody: () => null, BlockComment: () => null}));
        const state = EditorState.create({doc: Text.of(source.split(/\r?\n/)), extensions: [
            EditorState.lineSeparator.of('\r\n'), javaLanguage.configure({props}),
            mode === 'service' ? foldService.of((state, from, to) => !from ? {from: to, to: state.doc.length} : null) : [],
        ]});
        const tr = state.update({changes: {from: editFrom, to: editTo, insert}});
        console.log(JSON.stringify({mode, source, edit, edited, before: capture(state, source), after: capture(tr.state, edited)}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
