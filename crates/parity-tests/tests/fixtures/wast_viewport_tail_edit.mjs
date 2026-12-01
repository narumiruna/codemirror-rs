// Replay a WAST stage followed by an edit beyond the parser's reads.
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';
import {projectedOffsets} from './editor_line_offsets.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'cm-wast-tail-edit.'));
try {
    const {load} = pinnedModules(process.argv[2], scratch);
    const {EditorState, Text} = await load('@codemirror/state');
    const {Language, ensureSyntaxTree, syntaxTree} = await load('@codemirror/language');
    const {wastLanguage} = await load('@codemirror/lang-wast');
    Date.now = () => 4_000_000;
    for (const [name, ending, item, strict, opening, separator] of [
        ['strict LF keyword specialization', '\n', '(i32.const 0)', true, '(module', null],
        ['recovering UTF-8 CRLF', '\r\n', '(data "💡")', false, '(module @💡', null],
        ['explicit CRLF retains comment content', '\r\n', '(nop)', true, '(module ;; CR\r i32.const', '\r\n'],
        ['explicit LF keeps CR in physical CRLF', '\r\n', '(nop)', true, '(module ;; CR 🦀\r i32.const', '\n'],
    ]) {
        const count = 5_000;
        const source = opening + ending + (item + ending).repeat(count) + ')';
        const prefix = opening + ending + (item + ending).repeat(3_200);
        const target = (separator === '\n' ? prefix : prefix.replace(/\r\n/g,'\n')).length;
        const byteOffsets = text => separator === '\n'
            ? {byteAt: at => Buffer.byteLength(text.slice(0, at))}
            : projectedOffsets(text);
        const offsets = byteOffsets(source);
        const doc = separator ? Text.of(source.split(separator)) : source;
        const state = EditorState.create({doc,extensions:[wastLanguage.configure({strict}),separator ? EditorState.lineSeparator.of(separator) : []]});
        const original = syntaxTree(state);
        const stage = ensureSyntaxTree(state,target,30);
        if (!stage || stage.length < target || syntaxTree(state) !== original) throw Error('unexpected WAST stage');
        const at = state.doc.length - 1;
        const editAt = offsets.byteAt(at);
        const updated = state.update({changes:{from:at,insert:' '}}).state;
        const output = syntaxTree(updated);
        const bytes = Buffer.from(source);
        const changed = Buffer.concat([bytes.subarray(0,editAt),Buffer.from(' '),bytes.subarray(editAt)]).toString();
        const mapped = byteOffsets(changed);
        const depth = [];
        output.iterate({enter(node) { if (depth.length < 12) depth.push([node.name,mapped.byteAt(node.from),mapped.byteAt(node.to)]); }});
        console.log(JSON.stringify({name, ending,item,strict,opening,separator,count,editAt,
            target:offsets.byteAt(target),first:offsets.byteAt(original.length),stage:offsets.byteAt(stage.length),
            published:mapped.byteAt(output.length),through:mapped.byteAt(updated.field(Language.state).context.treeLen),
            retained:syntaxTree(state)===original,depth}));
    }
} finally {
    rmSync(scratch,{recursive:true,force:true});
}
