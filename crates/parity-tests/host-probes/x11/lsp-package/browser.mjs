// Only the checked-in host fragment supplied by the driver is mounted.
import {EditorView} from '@codemirror/view';
import {LSPClient, LSPPlugin} from '@codemirror/lsp-client';
let done;
globalThis.linksHost = {
    mount(fragment) {
        const client = new LSPClient({sanitizeHTML: () => fragment});
        const view = new EditorView({parent: document.body, extensions: client.plugin('memory:inert')});
        const start = document.body.appendChild(document.createElement('button'));
        const info = document.body.appendChild(document.createElement('div'));
        info.addEventListener('click', e => {
            e.preventDefault();
            const a = e.target.closest('a');
            if (a) globalThis.nativeSupport.push('activated=' + a.getAttribute('href'));
        }, true);
        info.innerHTML = LSPPlugin.get(view).docToHTML('ignored');
        const [right, one, two] = [...info.querySelectorAll('a')];
        const rect = a => a.getBoundingClientRect();
        if (two.title !== 'Manual title' || two.closest('td').colSpan !== 2 ||
            Math.abs(rect(right).right - rect(two).right) > 1 || rect(one).top <= rect(right).top ||
            rect(one).right >= rect(two).left) throw Error('title or merged grid');
        globalThis.nativeSupport = [];
        start.focus();
    },
    finish(){ done(); },
};
await new Promise(r => {done=r;});
