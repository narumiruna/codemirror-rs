import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {driveBrowser} from '../browser-driver.mjs';

export default function capture(chrome,args,url) {
    return driveBrowser(chrome,args,url,async ({page,evaluate,ready})=>{
        await ready('linksHost');
        const fragment=readFileSync(new URL('./links.html',import.meta.url),'utf8');
        await evaluate('linksHost.mount('+JSON.stringify(fragment)+')');
        async function key(key,modifiers=0) {
            for (const type of ['rawKeyDown','keyUp'])
                await page('Input.dispatchKeyEvent',{type,key,code:key,windowsVirtualKeyCode:key==='Tab'?9:13,modifiers});
        }
        for (const [target,shift,activate] of [['#right',false,true],['#one',false,false],['#two',false,true],['#one',true,true]]) {
            await key('Tab',shift?8:0);
            assert.equal(await evaluate('document.activeElement.getAttribute("href")'),target);
            if(activate) await key('Enter');
        }
        assert.equal(await evaluate('location.hash'),'');
        await evaluate('linksHost.finish()');
    });
}
