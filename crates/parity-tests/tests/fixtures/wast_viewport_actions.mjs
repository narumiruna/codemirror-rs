// Replay WAST selection, Enter and isolation from the pinned editor syntax.
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';
import {projectedOffsets} from './editor_line_offsets.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'cm-wast-viewport-actions.'));
try {
    const {load} = pinnedModules(process.argv[2], scratch);
    const {EditorState, EditorSelection} = await load('@codemirror/state');
    const {selectParentSyntax, insertNewlineAndIndent} = await load('@codemirror/commands');
    const {bidiIsolates} = await load('@codemirror/language');
    const {EditorView, Direction} = await load('@codemirror/view');
    const {NodeProp} = await load('@lezer/common');
    const {wastLanguage} = await load('@codemirror/lang-wast');
    function selection(marked) {
        let source = '';
        const heads = [];
        for (const ch of marked) {
            if (ch === '¦') heads.push(source.replace(/\r\n/g, '\n').length);
            else source += ch;
        }
        return {source, heads};
    }
    for (const [name, marked] of [
        ['expand nested WAST from a string', '(module\r\n  (func\r\n    (data "אב¦猫"))\r\n)'],
        ['expand both carets', '(module\n (i32.const 4¦2)\n (data "a¦b")\n)'],
    ]) {
        const {source, heads} = selection(marked), {byteAt} = projectedOffsets(source);
        let state = EditorState.create({doc: source, selection: EditorSelection.create(heads.map(at => EditorSelection.cursor(at)), heads.length - 1),
            extensions: [wastLanguage, EditorState.allowMultipleSelections.of(true)]});
        const steps = [];
        for (let i=0; i<10; i++) {
            const done = selectParentSyntax({state, dispatch: tr => {state = tr.state;}});
            steps.push([done, state.selection.ranges.map(r => [byteAt(r.from),byteAt(r.to),r.undirectional]), state.selection.mainIndex]);
            if (!done) break;
        }
        console.log(JSON.stringify({kind:'select',name,source, heads:heads.map(byteAt),steps}));
    }
    for (const [name, config, marked] of [
        ['split a spaced app', 'stock', '(   ¦   )'],
        ['empty delimiter list prevents splitting', 'empty', '(   ¦   )'],
        ['adjacent raw pair still splits', 'empty', '(¦)'],
        ['configured keyword closer', 'keyword', '(i32.const   ¦  42)'],
        ['spaced parens inside string', 'stock', '(data "(  ¦  )")'],
    ]) {
        const {source, heads:[anchor]} = selection(marked);
        const roles = config === 'empty' ? {'(': []} : config === 'keyword' ? {Keyword:['Number']} : null;
        const lang = roles ? wastLanguage.configure({props: [NodeProp.closedBy.add(roles)]}) : wastLanguage;
        const state = EditorState.create({doc:source,selection:{anchor}, extensions: lang});
        let result;
        insertNewlineAndIndent({state,dispatch:tr => {result = tr.state;}});
        const next = result.doc.toString();
        console.log(JSON.stringify({kind:'enter',name,source,config,next,at:projectedOffsets(source).byteAt(anchor),head:projectedOffsets(next).byteAt(result.selection.main.head)}));
    }
    const raw = '(module ;; אב\r\n  (; note\r body\r\n;)\r\n  (data "عرب 💡")\r\n)';
    for (const [name, custom, always, fragments] of [
        ['automatic bidi lines', false, false, ['אב','body','عرب']],
        ['custom visible isolate classes', true, true, ['אב','body','عرب']],
        ['disabled line comments', true, true, ['אב']],
    ]) {
        const lang = custom ? wastLanguage.configure({props: [NodeProp.isolate.add(node => ({LineComment:null, BlockComment:'ltr', String:'rtl'})[node.name])]}) : wastLanguage;
        const ext = bidiIsolates({alwaysIsolate: always});
        const [plugin] = ext;
        const state = EditorState.create({doc:raw,extensions:[lang,ext]});
        const source = state.doc.toString(), {byteAt} = projectedOffsets(raw);
        const visibleRanges = fragments.map(part => {const from = source.indexOf(part); return {from, to:from+part.length};});
        let value;
        const view = {state,textDirection:Direction.LTR,visibleRanges,plugin:k=>k===plugin?value:null};
        value = plugin.create(view);
        const ranges = [];
        const marks = state.facet(EditorView.bidiIsolatedRanges)[0](view);
        for(let it=marks.iter();it.value;it.next()) ranges.push([byteAt(it.from),byteAt(it.to),it.value.spec.attributes.dir]);
        console.log(JSON.stringify({kind:'iso',name,source:raw,custom,always,visible:visibleRanges.map(r=>[byteAt(r.from),byteAt(r.to)]),ranges}));
    }
} finally {
    rmSync(scratch,{recursive:true,force:true});
}
