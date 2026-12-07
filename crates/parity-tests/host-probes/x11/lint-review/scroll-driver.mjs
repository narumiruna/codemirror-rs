import assert from 'node:assert/strict';
import {driveBrowser} from '../browser-driver.mjs';

export default function drive(chrome, args, url) {
    return driveBrowser(chrome, args, url, async ({page, evaluate, ready}) => {
        await ready('scrollProbe');
        await page('Accessibility.enable');
        const output = [];
        async function check(phase) {
            const data = await evaluate('scrollProbe.measure()');
            const {nodes} = await page('Accessibility.getFullAXTree');
            const list = nodes.find(n => n.role.value === 'listbox');
            const close = nodes.find(n => n.role.value === 'button');
            const options = list.childIds.map(id => nodes.find(n => n.nodeId === id));
            assert.ok(options.length && options.every(n => n.role.value === 'option'));
            const prop = (n, field) => n.properties.find(p => p.name === field)?.value;
            const selected = options.filter(n => prop(n, 'selected')?.value);
            assert.deepEqual((prop(list, 'activedescendant')?.relatedNodes ?? []).map(n => n.backendDOMNodeId),
                selected.map(n => n.backendDOMNodeId));
            assert.equal(Boolean(prop(list, 'focused')?.value), data.owner === 'list');
            if (data.band.length) assert.ok(data.band[0] < data.band[1]);
            output.push(JSON.stringify({phase, ...data, list:list.name.value, close:close.name.value,
                count:options.length, first:options[0].name.value, selected:selected[0]?.name.value ?? null}));
        }
        async function key(key, code, windowsVirtualKeyCode, modifiers=0) {
            for (const type of ['keyDown','keyUp']) await page('Input.dispatchKeyEvent', {type, key, code, windowsVirtualKeyCode, modifiers});
        }
        await check('empty');
        await evaluate('scrollProbe.publish()'); await check('publish');
        await key('End','End',35); await check('end');
        await key('ArrowUp','ArrowUp',38); await check('tall-top');
        await key('ArrowUp','ArrowUp',38); await check('above');
        await key('ArrowDown','ArrowDown',40); await check('tall-bottom');
        await evaluate('scrollProbe.insert()'); await check('mapped');
        await key('Enter','Enter',13); await check('editor');
        await key('Backspace','Backspace',8); await check('removed');
        await key('M','KeyM',77,10); await check('refocus');
        await key('Home','Home',36); await check('home');
        await evaluate('scrollProbe.translate()'); await check('language');
        // Refocus the translated list (the old focused control was removed).
        await evaluate('scrollProbe.open()'); await key('End','End',35); await check('last');
        await key('Enter','Enter',13); await key('Backspace','Backspace',8); await check('no-successor');
        await key('M','KeyM',77,10); await key('PageDown','PageDown',34); await check('no-active');
        await evaluate('scrollProbe.clear()'); await check('clear');
        await evaluate(`scrollProbe.finish(${JSON.stringify(output)})`);
    });
}
