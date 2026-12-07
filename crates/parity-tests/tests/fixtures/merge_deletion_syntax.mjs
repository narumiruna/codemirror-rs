// capture_browser_fixture.mjs <archives> <chrome> @codemirror/merge,@codemirror/lang-json,@codemirror/lang-html,@codemirror/theme-one-dark <this file>
import {Text} from '@codemirror/state';
import {EditorView} from '@codemirror/view';
import {unifiedMergeView} from '@codemirror/merge';
import {HighlightStyle, syntaxHighlighting} from '@codemirror/language';
import {jsonLanguage} from '@codemirror/lang-json';
import {html} from '@codemirror/lang-html';
import {styleTags, tags} from '@lezer/highlight';
import {oneDarkHighlightStyle} from '@codemirror/theme-one-dark';

const layer = syntaxHighlighting(oneDarkHighlightStyle);
const configured = jsonLanguage.configure({props:[styleTags({String:tags.number})]});
const scoped = syntaxHighlighting(HighlightStyle.define([{tag:tags.string,color:'#ff0000'}], {scope:jsonLanguage}));
const rows = [];
function check(name,original,extensions,offset, options={}) {
    const view = new EditorView({doc:'null', parent:document.body, extensions:[...extensions, unifiedMergeView({original,...options})]});
    const row = view.contentDOM.querySelectorAll('.cm-deletedLine > del');
    const walker = document.createTreeWalker(row[0],NodeFilter.SHOW_TEXT);
    let pos=0, node;
    while ((node=walker.nextNode()) && pos+node.length<=offset) pos+=node.length;
    const el = node.parentElement, foreground = getComputedStyle(el).color.match(/\d+/g).map(c=>(+c).toString(16).padStart(2,'0')).join('');
    rows.push([name,row.length,foreground,+el.classList.contains('cm-deletedText')].join('\t'));
    view.destroy();
}
const str = '"'+'😀'.repeat(1498)+'x"'; // 2999 units of content, plus the virtual end at EOF.
check('3000 units', str,[jsonLanguage,layer],1);
check('3001 units', str+' ',[jsonLanguage,layer],1);
check('configured first', '"value"',[configured,jsonLanguage,layer],1);
check('stock first', '"value"',[jsonLanguage,configured,layer],1);
check('scoped suppresses fallback', '"value"',[jsonLanguage,scoped,syntaxHighlighting(oneDarkHighlightStyle,{fallback:true})],1);
check('fallback only','"value"',[jsonLanguage,syntaxHighlighting(oneDarkHighlightStyle,{fallback:true})],1);
check('no language','"value"',[layer],1);
check('unpaired unit',Text.of(['"\ud800"']),[jsonLanguage,layer],1);
check('mounted script','<script>const v = 31</script>',[html(),layer],10);
globalThis.nativeSupport = rows;
