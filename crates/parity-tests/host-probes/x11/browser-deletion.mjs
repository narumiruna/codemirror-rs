// capture_browser_fixture.mjs <archives> <chrome> @codemirror/merge,@codemirror/lang-json,@codemirror/theme-one-dark <this file>
import {unifiedMergeView} from '@codemirror/merge';
import {EditorView} from '@codemirror/view';
import {json} from '@codemirror/lang-json';
import {syntaxHighlighting} from '@codemirror/language';
import {oneDarkHighlightStyle} from '@codemirror/theme-one-dark';

const original = '{\n"alpha": 12345,\n"shared": false\n}';
const draft = original.replace('alpha', 'beta').replace('12345', '67890');
const traces = [], pixels = [];
for (const phase of ['initial', 'no-changes', 'no-syntax', 'no-layer']) {
    // New widgets: the upstream DOM cache is keyed by chunk identity.
    const view = new EditorView({doc:draft, parent:document.body, extensions:[
        json(), phase === 'no-layer' ? [] : syntaxHighlighting(oneDarkHighlightStyle),
        unifiedMergeView({original, highlightChanges:phase !== 'no-changes', syntaxHighlightDeletions:phase !== 'no-syntax'}),
        EditorView.theme({'.cm-deletedChunk':{backgroundColor:'white', color:'black'}}),
    ]});
    const del = view.contentDOM.querySelector('.cm-deletedLine > del');
    const runs = [];
    let pos = 0;
    for (const node of del.childNodes) {
        const text = node.textContent;
        if (!text) continue;
        const el = node.nodeType === Node.ELEMENT_NODE ? node : del;
        const style = getComputedStyle(el);
        const color = style.color.match(/\d+/g).map(c => (+c).toString(16).padStart(2, '0')).join('');
        const changed = el.classList.contains('cm-deletedText');
        if (pos <= 10 && pos + text.length > 10) {
            pixels.push(`glyph=deletion-${phase} value=#${color}`);
            const [r,g,b,a] = style.backgroundColor.match(/[\d.]+/g).map(Number);
            const fill = [r,g,b].map(c=>Math.round(255+(c-255)*a).toString(16).padStart(2,'0')).join('');
            pixels.push(`paint=deletion-${phase} value=#${fill}`);
        }
        const last = runs.at(-1);
        if (last && last.color === color && last.changed === changed) last.end += text.length;
        else runs.push({start:pos,end:pos+text.length,color,changed});
        pos += text.length;
    }
    traces.push(`deletion=${phase} text=${del.textContent} runs=${runs.map(r=>`${r.start}..${r.end}:#${r.color}:${+r.changed}`).join('|')}`);
    view.destroy();
}
globalThis.nativeSupport = [...pixels, ...traces];
