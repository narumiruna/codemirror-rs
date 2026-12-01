import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import {EventEmitter, once} from 'node:events';
import {setTimeout as delay} from 'node:timers/promises';

export async function driveBrowser(chrome, args, url, drive) {
    // Use the browser's private debugging pipe, not an open debugging port.
    const proc = spawn(chrome, [...args, '--remote-debugging-pipe'], {
        stdio: ['ignore', 'ignore', 'inherit', 'pipe', 'pipe'],
    });
    const [send, receive] = proc.stdio.slice(3);
    const pending = new Map();
    const events = new EventEmitter();
    let id = 0, buffer = '';
    receive.setEncoding('utf8').on('data', chunk => {
        buffer += chunk;
        for (let end; (end = buffer.indexOf('\0')) >= 0;) {
            const message = JSON.parse(buffer.slice(0,end));
            buffer = buffer.slice(end+1);
            const waiting = pending.get(message.id);
            if (waiting) {
                pending.delete(message.id);
                if (message.error) waiting.reject(new Error(JSON.stringify(message.error)));
                else waiting.resolve(message.result);
            } else if (message.method) {
                events.emit(`${message.sessionId}:${message.method}`, message.params);
            }
        }
    });
    function stop(error) {
        for (const {reject} of pending.values()) reject(error);
        pending.clear();
    }
    proc.on('error', stop);
    send.on('error', stop);
    proc.on('exit', () => stop(new Error('Chromium exited before capture')));
    const timeout = AbortSignal.timeout(12_000);
    timeout.addEventListener('abort', () => stop(timeout.reason), {once:true});
    function call(method, params = {}, sessionId) {
        timeout.throwIfAborted();
        assert.equal(proc.exitCode, null, 'Chromium must still be running');
        return new Promise((resolve,reject) => {
            const request = {id: ++id, method, params, sessionId};
            pending.set(request.id, {resolve,reject});
            send.write(JSON.stringify(request) + '\0');
        });
    }
    try {
        const {targetId} = await call('Target.createTarget', {url:'about:blank'});
        const {sessionId} = await call('Target.attachToTarget', {targetId, flatten:true});
        const page = (method, params) => call(method,params,sessionId);
        const evaluate = async expression => {
            const response = await page('Runtime.evaluate', {expression, awaitPromise:true, returnByValue:true});
            assert.ok(!response.exceptionDetails, JSON.stringify(response.exceptionDetails));
            return response.result.value;
        };
        await page('Page.navigate',{url});
        async function ready(name) {
            while (!await evaluate(`Boolean(globalThis.${name})`)) {
                const error = await evaluate('document.getElementById("capture")?.textContent');
                assert.ok(!error, error);
                await delay(25);
            }
        }
        const nextEvent = method => once(events, `${sessionId}:${method}`, {signal:timeout}).then(([params]) => params);
        await drive({page, evaluate, ready, nextEvent});
        let result;
        while (!(result = await evaluate('document.getElementById("capture")?.textContent'))) await delay(25);
        return result;
    } finally {
        if (proc.pid && proc.exitCode == null && proc.signalCode == null) {
            const exited = once(proc, 'exit');
            const kill = setTimeout(() => proc.kill('SIGKILL'), 500);
            try {
                await call('Browser.close').catch(() => {});
                await exited;
            } catch {
                // The capture deadline may already have expired.
                await exited;
            } finally {
                clearTimeout(kill);
            }
        }
    }
}
