import assert from 'node:assert/strict';
import {setTimeout as delay} from 'node:timers/promises';
import {driveBrowser} from './browser-driver.mjs';

export default function drive(chrome,args,url) {
    return driveBrowser(chrome,args,url,async ({page,evaluate,ready}) => {
        await ready('lintOracle');
        async function key(key,code,windowsVirtualKeyCode,label,modifiers=0) {
            for (const type of ['keyDown','keyUp']) {
                await page('Input.dispatchKeyEvent',{type,key,code,windowsVirtualKeyCode,modifiers});
            }
            await evaluate(`lintOracle.report(${JSON.stringify(label)})`);
        }
        await key('F8','F8',119,'f8');
        await key('M','KeyM',77,'m',10);
        await evaluate('lintOracle.sample()');
        await key('ArrowDown','ArrowDown',40,'down');
        const {x,y} = await evaluate('lintOracle.firstRow()');
        for (const type of ['mousePressed','mouseReleased']) {
            await page('Input.dispatchMouseEvent',{type,x,y,button:'left',clickCount:1});
        }
        await evaluate('lintOracle.report("lint-click")');
        await key('ArrowDown','ArrowDown',40,'down');
        await key('r','KeyR',82,'r');
        await key('Enter','Enter',13,'enter');
        await key('z','KeyZ',90,'z',2);
        await key('M','KeyM',77,'m',10);
        await key('Home','Home',36,'home');
        const button = await evaluate('lintOracle.actionButton()');
        await page('Input.dispatchMouseEvent',{type:'mousePressed',...button,button:'left',clickCount:1});
        await evaluate('lintOracle.report("lint-button")');
        await page('Input.dispatchMouseEvent',{type:'mouseReleased',...button,button:'left',clickCount:1});
        await evaluate('lintOracle.report("lint-click")');
        await key('Enter','Enter',13,'enter');
        await key('z','KeyZ',90,'z',2);
        await key('M','KeyM',77,'m',10);
        await key('Escape','Escape',27,'escape');
        const point = await evaluate('lintOracle.hoverPoint()');
        await page('Input.dispatchMouseEvent',{type:'mouseMoved',...point});
        for (let i=0; i<65 && !(await evaluate('lintOracle.hoverLabel()')); i++) await delay(10);
        assert.equal(await evaluate('lintOracle.hoverLabel()'),'first');
        await evaluate('lintOracle.report("lint-hover"); lintOracle.sampleHover()');
        await key('Backspace','Backspace',8,'backspace');
        await key('z','KeyZ',90,'z',2);
        await evaluate('lintOracle.finish()');
    });
}
