import assert from 'node:assert/strict';
import {driveBrowser} from './browser-driver.mjs';

export default function drive(chrome, args, url) {
    return driveBrowser(chrome, args, url, async ({page, evaluate, ready}) => {
        await ready('a11yOracle');
        await page('Accessibility.enable');
        const transcript = [];
        async function report(phase) {
            const dom = await evaluate('a11yOracle.observe()');
            const {nodes} = await page('Accessibility.getFullAXTree');
            for (const label of ['Editor','Find']) {
                const key = label.toLowerCase();
                const node = nodes.find(node => node.role?.value === 'textbox' && node.name?.value === label);
                if (!dom[label]) {
                    assert.equal(node,undefined,`no ${label} control`);
                    transcript.push(`ax=${phase}/${key} missing`);
                    continue;
                }
                assert.ok(node,`expected ${label} textbox`);
                const property = name => node.properties?.find(p => p.name === name)?.value?.value;
                assert.match(String(property('editable')), /^(richtext|plaintext)$/);
                const {text,selection,placeholder} = dom[label];
                assert.equal(node.value?.value ?? '',text);
                // AT-SPI only exposes placeholders for empty inputs. Compare that subset.
                const hint = text ? '' : placeholder;
                transcript.push(`ax=${phase}/${key} name=${node.name.value} multiline=${Boolean(property('multiline'))} focused=${Boolean(property('focused'))} text=${JSON.stringify(text)} selection=${selection} placeholder=${JSON.stringify(hint)}`);
            }
        }
        async function key(key, code, windowsVirtualKeyCode, modifiers = 0) {
            for (const type of ['keyDown', 'keyUp']) {
                await page('Input.dispatchKeyEvent', {type, key, code, windowsVirtualKeyCode, modifiers});
            }
        }
        await report('initial');
        await evaluate('a11yOracle.select()');
        await report('selected');
        await key('f','KeyF',70,2);
        await report('open');
        await key('Backspace','Backspace',8);
        await report('empty');
        await key('Escape','Escape',27);
        await report('closed');
        await evaluate('a11yOracle.completion()');
        async function popup(phase, open, composing) {
            const session = await evaluate('a11yOracle.completionState()');
            assert.equal(session.composing, composing);
            assert.equal(session.status, open ? 'active' : null);
            assert.deepEqual(session.options, open ? ['alpha','alpine'] : []);
            assert.deepEqual(session.picked, open ? [] : ['alpine']);
            const {nodes} = await page('Accessibility.getFullAXTree');
            const editor = nodes.find(node => node.role?.value === 'textbox' && node.name?.value === 'Editor');
            const prop = (node, name) => node.properties?.find(p => p.name === name)?.value;
            assert.ok(prop(editor, 'focused')?.value);
            const list = nodes.find(node => node.role?.value === 'listbox');
            assert.equal(Boolean(list), open);
            const controls = prop(editor, 'controls')?.relatedNodes ?? [];
            const active = prop(editor, 'activedescendant')?.relatedNodes ?? [];
            let selected = '-';
            if (open) {
                assert.deepEqual(controls.map(n => n.backendDOMNodeId), [list.backendDOMNodeId]);
                const row = nodes.find(n => n.role?.value === 'option' && prop(n, 'selected')?.value);
                assert.ok(list.childIds.includes(row.nodeId));
                assert.deepEqual(active.map(n => n.backendDOMNodeId), [row.backendDOMNodeId]);
                selected = row.name.value;
                assert.equal(selected, session.selected);
                assert.equal(selected, session.options[session.index]);
            } else {
                assert.deepEqual(controls, []);
                assert.deepEqual(active, []);
                assert.equal(session.index, null);
            }
            transcript.push(`ax=${phase} text=${JSON.stringify(editor.value.value)} focused=true controls=${open ? 'listbox' : '-'} selected=${selected} composing=${composing}`);
        }
        await popup('completion', true, false);
        await key('ArrowDown','ArrowDown',40);
        await popup('moved', true, false);
        await page('Input.imeSetComposition', {text: '´', selectionStart: 1, selectionEnd: 1});
        await popup('preedit', true, true);
        await page('Input.insertText', {text: 'é'});
        await popup('commit', true, false);
        for (const type of ['keyDown','keyUp'])
            await page('Input.dispatchKeyEvent', {type, key: 'e', code: 'KeyE', windowsVirtualKeyCode: 69, ...(type === 'keyDown' ? {text:'e'} : {})});
        await popup('ordinary', false, false);
        await evaluate(`a11yOracle.finish(${JSON.stringify(transcript)})`);
    });
}
