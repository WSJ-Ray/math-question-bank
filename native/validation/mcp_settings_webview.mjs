// Windows: node native/validation/mcp_settings_webview.mjs <desktop-exe> <mcp_settings_probe.exe>
// Build the second argument with -p mathbank-desktop --example mcp_settings_probe.
import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {constants,realpathSync} from 'node:fs';
import {copyFile,mkdir,mkdtemp,writeFile,rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {basename,dirname,join,resolve} from 'node:path';
assert.equal(process.platform,'win32');
assert.equal(process.argv.length,4);
const [desktop,probe]=process.argv.slice(2).map(p=>realpathSync.native(resolve(p)));
const temp=realpathSync.native(tmpdir()), lab=await mkdtemp(join(temp,'mb-settings-'));
try {
    const env={};
    for(const k of ['SYSTEMROOT','WINDIR','COMSPEC','SYSTEMDRIVE','PROCESSOR_ARCHITECTURE','NUMBER_OF_PROCESSORS','PROGRAMFILES','PROGRAMFILES(X86)','PROGRAMDATA'])
        if(process.env[k]) env[k]=process.env[k];
    for(const k of ['HOME','USERPROFILE','APPDATA','LOCALAPPDATA','TEMP','TMP','PATH','CODEX_HOME','CLAUDE_CONFIG_DIR','XDG_CONFIG_HOME']) {
        env[k]=join(lab,k); await mkdir(env[k]);
    }
    const bank=join(lab,'我的 临时题库'), dir=join(lab,'设置 验收');
    await mkdir(dir); const exe=join(dir,'MathBank.exe');
    await copyFile(probe,exe,constants.COPYFILE_EXCL);
    const run=(app,args)=>spawnSync(app,args,{cwd:lab,env,windowsHide:true,encoding:'utf8',timeout:90_000,maxBuffer:128*1024});
    const first=run(desktop,['--new-library',bank,'--check']);
    assert.ifError(first.error);assert.equal(first.status,0,first.stderr);assert(JSON.parse(first.stdout).health.ready);
    await writeFile(join(bank,'.desktop-validation'),'mcp-settings-fixture',{flag:'wx'});
    const p=run(exe,['--library',bank]);assert.ifError(p.error);assert.equal(p.status,0,p.stdout+'\n'+p.stderr);
    assert.match(p.stdout,/pass-settings/);
    console.log('PASS: real WebView2 + Rust IPC; settings entry, four clients and paths, pending state, fast switch, rejection and recovery; explicit copy verified with test-only clipboard.');
} finally {
    const resolved=realpathSync.native(lab);assert.equal(dirname(resolved),temp);assert(basename(resolved).startsWith('mb-settings-'));
    await rm(resolved,{recursive:true,force:false,maxRetries:5,retryDelay:200});
}
