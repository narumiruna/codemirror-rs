import assert from 'node:assert/strict';
import {driveBrowser} from './browser-driver.mjs';

export default function capture(chrome,args,url) {
    return driveBrowser(chrome,args,url,async ({page,evaluate,ready}) => {
        assert.equal((await page('Browser.getVersion')).product,'Chrome/159.0.8154.6');
        await ready('managedContract');
        await page('Input.dispatchMouseEvent',{type:'mouseMoved',...await evaluate('managedContract.hit()')});
        await Promise.all([evaluate('managedContract.run()'), (async()=>{
            for(const selector of ['input:checked','tbody a','p strong a']) {
                const point=await evaluate(`managedContract.point(${JSON.stringify(selector)})`);
                for(const type of ['mousePressed','mouseReleased'])
                    await page('Input.dispatchMouseEvent',{type,...point,button:'left',clickCount:1});
            }
        })()]);
    });
}
