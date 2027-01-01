// Run against the real native executables. The only writable library is
// freshly created under a private temporary root belonging to this process.
import assert from 'node:assert/strict';
import {spawn, spawnSync} from 'node:child_process';
import {mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync} from 'node:fs';
import {createRequire} from 'node:module';
import {createServer} from 'node:net';
import {tmpdir} from 'node:os';
import {dirname, join} from 'node:path';
import {setTimeout as pause} from 'node:timers/promises';
import {fileURLToPath} from 'node:url';
const {chromium}=createRequire(import.meta.url)('playwright');
const [desktop,cli]=process.argv.slice(2).map(p=>realpathSync(p));
assert.ok(desktop && cli,'usage: upstream_editor_browser.mjs <desktop> <cli>');
const parent=realpathSync(tmpdir());
const root=mkdtempSync(join(parent,'MathBank-browser-'));
const marker=join(root,'.mathbank-validation');
writeFileSync(marker,'editor');
const library=join(root,'合成编辑库');
const run=(file,args)=>{
    const result=spawnSync(file,args,{encoding:'utf8',cwd:root,windowsHide:true,timeout:60000});
    assert.equal(result.status,0,'native command failed: '+args[0]);
    return JSON.parse(result.stdout);
};
const server=createServer();
await new Promise((resolve,reject)=>server.once('error',reject).listen(0,'127.0.0.1',resolve));
const {port}=server.address();
await new Promise(resolve=>server.close(resolve));
const origin='http://127.0.0.1:'+port;
let child,browser,exited;
try {
    const initial=run(desktop,['--check','--new-library',library]);
    assert.equal(initial.health.checks.automatic_backup,'stopped');
    child=spawn(cli,['serve',library,'--port',String(port)],{cwd:root,windowsHide:true,stdio:'ignore'});
    exited=new Promise(resolve=>{
        child.once('error',()=>resolve(-1));
        child.once('exit',code=>resolve(code));
    });
    const health=async()=> (await fetch(origin+'/healthz',{redirect:'error',signal:AbortSignal.timeout(4000)})).json();
    let active;
    for(let n=0;n<150 && !active;n++){
        try { active=await health(); } catch {await pause(100);}
    }
    assert.equal(active?.project_instance_id,initial.health.project_instance_id);
    assert.equal(active.ready,true);
    browser=await chromium.launch({chromiumSandbox:true,executablePath:process.env.CHROMIUM_PATH || undefined});
    const page=await browser.newPage({viewport:{width:1400,height:900}});
    const errors=[];
    page.on('pageerror',e=>errors.push(e.message));
    page.on('console',m=>{if(m.text().startsWith('Editor validation failed')) console.error(m.text());});
    await page.route('**/*',route=>new URL(route.request().url()).origin===origin?route.continue():route.abort());
    await page.addInitScript({path:fileURLToPath(new URL('./upstream_editor_probe.js',import.meta.url))});
    for(let i=0;i<2;i++){
        await page.goto(origin+'/');
        await page.waitForFunction(()=>document.title.startsWith('mathbank-lab:'),null,{timeout:30000});
        assert.equal(await page.title(),'mathbank-lab:pass-editor');
        assert.deepEqual(errors,[]);
    }
    console.log('Chromium editor, cross-field search, late acknowledgements and draft conflict passed twice.');
    const end=Date.now()+85000;
    let status;
    do {
        const report=await health();
        assert.equal(report.server_instance_id,active.server_instance_id);
        status=report.checks.automatic_backup;
        if(status==='ready'||status==='retry')break;
        await pause(500);
    } while(Date.now()<end);
    assert.equal(status,'ready');
    await page.evaluate(()=>refreshLibraryBackupStatus());
    assert.match(await page.locator('#libraryBackupState').textContent(), /自动备份检查已通过/);
    const store=join(library,'.system_generated','automatic-backup-v4');
    const index=JSON.parse(readFileSync(join(store,'index.json'),'utf8'));
    assert.equal(index.records.length,1);
    assert.equal(index.records[0].kind,'incremental');
    const response=await page.evaluate(async id=>(await fetch('/api/shutdown',{
        method:'POST',headers:{'X-MathBank-Launch-Id':id}
    })).status,active.server_instance_id);
    assert.equal(response,200);
    assert.equal(await Promise.race([exited,pause(8000,-2,{ref:false})]),0);
    const tick=run(cli,['backup-tick',library]);
    assert.equal(tick.reused_snapshot,true);
    assert.equal(tick.backup,index.records[0].id);
    const archive=join(root,'verified.zip');
    run(cli,['backup-materialize',join(store,'incremental'),tick.backup,archive]);
    const proof=run(cli,['verify-backup',archive]);
    assert.equal(proof.row_counts.questions,1);
    assert.equal(proof.assets_complete,true);
    console.log('Native timer, shutdown, same-day reuse and verified reconstruction passed.');
} finally {
    await browser?.close();
    if(child?.pid && child.exitCode===null && child.signalCode===null){
        child.kill();
        await Promise.race([exited,pause(4000)]);
    }
    if(dirname(realpathSync(root))===parent && readFileSync(marker,'utf8')==='editor') {
        rmSync(root,{recursive:true,force:true,maxRetries:5});
    }
}
