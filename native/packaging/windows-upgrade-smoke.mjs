// Windows installer entry-point regression: isolated identities locally; real release assets ONLY on a fresh hosted runner.
// Local: node native/packaging/windows-upgrade-smoke.mjs --fixture <official 3.2.0 portable exe> <new portable exe>
// CI:    node native/packaging/windows-upgrade-smoke.mjs --hosted <official 3.2.0 setup> <new setup> <new portable exe>
import assert from 'node:assert/strict';
import {execFileSync, spawnSync, spawn} from 'node:child_process';
import {createHash, randomUUID} from 'node:crypto';
import {mkdtempSync,mkdirSync,copyFileSync,readFileSync,writeFileSync,existsSync,readdirSync,realpathSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {DatabaseSync} from 'node:sqlite';
import {join,resolve,dirname,basename} from 'node:path';
import {setTimeout as pause} from 'node:timers/promises';

const [mode,...files]=process.argv.slice(2);
assert.equal(process.platform,'win32');
const fixture=mode==='--fixture';
assert(fixture?files.length===2:mode==='--hosted' && files.length===3 &&
    process.env.GITHUB_ACTIONS==='true' && process.env.MATHBANK_RUNNER_TYPE==='github-hosted' &&
    process.env.GITHUB_REPOSITORY==='WSJ-Ray/math-question-bank','production installer tests require a fresh GitHub-hosted runner');
const root=mkdtempSync(join(realpathSync.native(tmpdir()),'MathBank 更新验收 '));
const id=randomUUID(), canonical='local.mathbank.desktop-p10.', family=fixture?'mbqa.'+id.slice(0,13)+'.':canonical;
const ver=JSON.parse(readFileSync('native/client/tauri.conf.json')).version;
const stableKey='HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\'+family+'3.2.0.c396741_is1';
const other=stableKey.replace('3.2.0.c396741','3.1.1.fixture'), dir=join(root,'已登记程序'), exe=join(dir,'MathBank.exe');
const group='MathBank QA '+id, bank=join(dir,'MathBank-data');
const hash=p=>createHash('sha256').update(readFileSync(p)).digest('hex');
const oldDigest='e153e7a3412a73043e6d3c723148304db549e57cdb9142fd232e7f29885c2ef4';
const newExe=resolve(files.at(-1)), newDigest=hash(newExe);
const run=(bin,args,extra={})=>{
    const r=spawnSync(bin,args,{cwd:root,windowsHide:true,timeout:120000,encoding:'utf8',...extra});
    assert.ifError(r.error); assert.equal(r.signal,null); return r;
};
const reg=(...args)=>run('reg.exe',[...args,'/reg:64']);
assert.notEqual(reg('query',stableKey).status,0,'refuse to use an existing installation');
assert.notEqual(reg('query',other).status,0);
let serial=0;
const install=(app,args=[],ok=true)=>{
    const log=join(root,'setup-'+(++serial)+'.log');
    const r=run(app,['/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART','/GROUP='+group,'/TASKS=!desktopicon','/LOG='+log,...args]);
    const trace=existsSync(log)?readFileSync(log,'utf8'):'no installer log';
    assert.equal(r.status===0,ok,'unexpected installer result '+r.status+' '+log+'\n'+trace.slice(-1400));
    return trace;
};
const profile=join(root,'isolated-profile'); mkdirSync(profile);
const env={SYSTEMROOT:process.env.SYSTEMROOT,WINDIR:process.env.WINDIR,PATH:join(process.env.SYSTEMROOT,'System32'),
    APPDATA:profile,LOCALAPPDATA:profile,USERPROFILE:profile,HOME:profile,TEMP:root,TMP:root};
function check(args) {
    const r=run(exe,['--check',...args],{env}); assert.equal(r.status,0,r.stderr);
    const reply=JSON.parse(r.stdout); assert.equal(reply.health.ready,true); return reply.health.project_instance_id;
}
const walk=p=>readdirSync(p,{withFileTypes:true}).sort((a,b)=>a.name.localeCompare(b.name)).flatMap(e=>
    e.isDirectory()?walk(join(p,e.name)):[[join(p,e.name),hash(join(p,e.name))]]);
function compile(template, payload, version, revision, label) {
    assert(fixture && family!==canonical);
    const stage=join(root,label); mkdirSync(stage);
    const script=template.replaceAll(canonical,family)
        .replace(/^DefaultDirName=.*$/m,'DefaultDirName='+join(root,'isolated-default'))
        .replace(/^DefaultGroupName=.*$/m,'DefaultGroupName='+group)
        .replaceAll('{userdesktop}',stage).replace('Compression=lzma2','Compression=none');
    assert(!script.includes(canonical) && !script.includes('DefaultDirName={localappdata}'));
    writeFileSync(join(stage,'windows.iss'),'\uFEFF'+script);
    copyFileSync(payload,join(stage,'MathBank.exe')); copyFileSync('static/favicon.ico',join(stage,'MathBank.ico'));
    const c=run(join(process.env['ProgramFiles(x86)'],'Inno Setup 6','ISCC.exe'),
        ['/Q','/DVersion='+version,'/DRevision='+revision,'/DDigest='+hash(payload),join(stage,'windows.iss')]);
    assert.equal(c.status,0,c.stderr+'\n'+c.stdout);
    return join(stage,'MathBank-'+version+'-Windows-x64-Setup.exe');
}

let oldSetup,newSetup,abortSetup,downgrade;
if(fixture) {
    const oldExe=resolve(files[0]); assert.equal(hash(oldExe),oldDigest);
    const old=execFileSync('git',['show','c396741a0128ddce09809f7b4e30cec44d70ea1d:native/packaging/windows.iss'],{encoding:'utf8'});
    const current=readFileSync('native/packaging/windows.iss','utf8');
    oldSetup=compile(old,oldExe,'3.2.0','c396741','baseline');
    newSetup=compile(current,newExe,ver,'fixture','current');
    const marker='[Icons]';
    const injected='Source: "{tmp}\\\\missing-required-test-file"; DestDir: "{app}"; Flags: external;\n';
    const fail=current.replace(marker,injected+marker);
    assert(fail.includes(injected+marker));
    abortSetup=compile(fail,newExe,ver,'fixture','interrupted');
    downgrade=compile(current,oldExe,'3.2.0','fixture','downgrade');
} else {
    oldSetup=resolve(files[0]);newSetup=resolve(files[1]);
    assert.equal(hash(oldSetup),'4d47f5eee23bdf5a5f6cdadbb9a2e1f3a39f6195d02ea6a38c98435aa60c4bd7');
}

const occupied=join(root,'existing-unregistered'); mkdirSync(occupied);
const sentinel=join(occupied,'keep.txt'); writeFileSync(sentinel,'untouched');
install(newSetup,['/DIR='+occupied],false);
assert.equal(readFileSync(sentinel,'utf8'),'untouched'); assert(!existsSync(join(occupied,'MathBank.exe')));
install(oldSetup,['/DIR='+dir]);
assert.equal(hash(exe),oldDigest);
const instance=check(['--new-library',bank]); assert(instance);
const leaf='0123456789abcdef0123456789abcdef.png', pic=join(bank,'static','uploads',leaf);
copyFileSync('static/favicon.png',pic);
const database=join(bank,'math_question_bank.db'), question='3.2.0 合成题：1 + 2 = ?';
const db=new DatabaseSync(database);
try { db.prepare('INSERT INTO questions (content, answer_markdown, image_paths) VALUES (?, ?, ?)').run(question,'3',JSON.stringify([leaf])); } finally { db.close(); }
const before=walk(bank);
const pristine=()=>assert.deepEqual(walk(bank),before,'installer changed synthetic library bytes');
const diverted=join(root,'would-be-empty-library');
assert(install(newSetup,['/DIR='+diverted],false).includes('更新只能使用')); assert(!existsSync(diverted)); pristine();
assert.equal(reg('add',other,'/v','DisplayName','/d','Synthetic MathBank','/f').status,0);
try { assert(install(newSetup,[],false).includes('检测到其他独立登记')); pristine(); } finally { assert.equal(reg('delete',other,'/f').status,0); }
const active=spawn(exe,['mcp',bank],{cwd:root,env,stdio:['pipe','pipe','pipe'],windowsHide:true});
const ended=new Promise((res,rej)=>{active.once('error',rej); active.once('close',res);});
try {
    await pause(500); assert.equal(active.exitCode,null,'synthetic MathBank did not stay open');
    assert(install(newSetup,[],false).includes('请保存工作')); assert.equal(hash(exe),oldDigest);
} finally { active.stdin.end(); await ended; }
pristine();
if (fixture) {
    assert(install(abortSetup,[],false).includes('Rolling back changes')); pristine();
    assert.equal(hash(exe),oldDigest,'failed upgrade did not restore prior application');
    assert.equal(reg('query',stableKey,'/v','DisplayVersion').status,0);
}
install(newSetup); pristine(); assert.equal(hash(exe),newDigest);
assert.equal(hash(join(dir,'MathBank-3.2.0.exe.bak')),oldDigest);
assert(reg('query',stableKey,'/v','DisplayVersion').stdout.includes(ver));
assert(reg('query','HKCU\\Software\\'+family+'3.2.0.c396741','/v','MathBankPayloadSHA256').stdout.toLowerCase().includes(newDigest));
install(newSetup,[],false); if(fixture) install(downgrade,[],false);
pristine(); assert.equal(check([]),instance,'updated program did not reopen the same default library');
const reader=new DatabaseSync(database,{readOnly:true});
try { assert.equal(reader.prepare('SELECT answer_markdown FROM questions WHERE content=?').get(question).answer_markdown,'3'); } finally { reader.close(); }
assert.equal(hash(pic),hash('static/favicon.png'));
const afterCheck=walk(bank);
const uninstaller=join(dir,'unins000.exe');
assert.equal(readdirSync(dir).filter(s=>/^unins\d+\.exe$/i.test(s)).length,1,'multiple uninstallers');
install(uninstaller); assert(!existsSync(exe)); assert.deepEqual(walk(bank),afterCheck);
assert.notEqual(reg('query',stableKey).status,0);
const fresh=join(root,'全新安装'); install(newSetup,['/DIR='+fresh]); assert.equal(hash(join(fresh,'MathBank.exe')),newDigest);
assert(!existsSync(join(fresh,'MathBank-data'))); install(join(fresh,'unins000.exe'));
assert.notEqual(reg('query',stableKey).status,0);
assert.equal(dirname(realpathSync.native(root)),realpathSync.native(tmpdir())); assert(basename(root).startsWith('MathBank 更新验收 '));
try { rmSync(root,{recursive:true,force:true,maxRetries:3,retryDelay:250}); } catch (e) { console.warn('Isolated fixture retained for cleanup:',root,e.code); }
console.log('PASS: fresh setup and registered 3.2.0 upgrade; same default library instance and attachment bytes; running app, ambiguous registrations, occupied and alternate paths, same version, and uninstall.'+(fixture?' Injected rollback and downgrade refusal passed.':' Real published baseline and exact newly built Setup exercised.'));

