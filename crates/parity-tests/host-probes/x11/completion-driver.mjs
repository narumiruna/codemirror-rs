import assert from 'node:assert/strict';
import {setTimeout as delay} from 'node:timers/promises';
import {driveBrowser} from './browser-driver.mjs';

export default function drive(chrome, args, url) {
    return driveBrowser(chrome, args, url, async ({page,evaluate,ready}) => {
        await ready('completionOracle');
        async function key(key,code,windowsVirtualKeyCode,modifiers=0,text) {
            const params = {key, code, windowsVirtualKeyCode, modifiers};
            await page('Input.dispatchKeyEvent',{type:'keyDown',...params,text});
            await page('Input.dispatchKeyEvent',{type:'keyUp',...params});
        }
        const report = (label, text) => evaluate(`completionOracle.report(${JSON.stringify(label)},${JSON.stringify(text ?? '')})`);
        async function settle(expected) {
            let status;
            for (let i=0; i<60; i++) {
                status = await evaluate('completionOracle.state()');
                if (status !== 'pending') break;
                await delay(10);
            }
            assert.equal(status,expected);
            await report('ready');
        }
        async function open() {
            await key(' ','Space',32,2);
            await report('space');
            await settle('active');
        }
        async function down() {
            await key('ArrowDown','ArrowDown',40);
            await report('down');
        }
        async function undo() {
            await key('z','KeyZ',90,2);
            await report('z');
        }
        await open();
        await evaluate('completionOracle.sample("completion-first",0); completionOracle.sample("completion-other",1)');
        for (const [name, code, label, index] of [
            ['PageDown',34,'page-first',3], ['PageDown',34,'page-last',5],
            ['PageUp',33,'page-back',2], ['PageUp',33,'page-top',0],
        ]) {
            await key(name,name,code);
            await report(name.toLowerCase());
            await evaluate(`completionOracle.sample("${label}",${index})`);
        }
        await down();
        await evaluate('completionOracle.sample("completion-next",1)');
        await key('l','KeyL',76,0,'l');
        await report('type','l');
        await delay(550);
        await key('Enter','Enter',13);
        await report('enter');
        await undo();
        await open();
        await down();
        await key('.','Period',190,0,'.');
        await report('type','.');
        await settle('inactive');
        await undo();
        await open();
        await key('Escape','Escape',27);
        await report('escape');
        await evaluate('completionOracle.finish()');
    });
}
