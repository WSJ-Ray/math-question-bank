// Windows release acceptance: there is exactly one app executable in the fixture.
// Usage: node native/validation/mcp_unified_smoke.mjs <path-to-MathBank.exe>
import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { constants, realpathSync } from 'node:fs';
import { copyFile, mkdir, mkdtemp, readFile, readdir, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { basename, dirname, join, resolve } from 'node:path';
import { createInterface } from 'node:readline';

const version = '2025-11-25';
const canonical = p => realpathSync.native(p);
const digest = async p => createHash('sha256').update(await readFile(p)).digest('hex');
const timeout = 30_000;

async function profile(root) {
    const env = {};
    const keys = ['SYSTEMROOT','WINDIR','COMSPEC','SYSTEMDRIVE','PROCESSOR_ARCHITECTURE','NUMBER_OF_PROCESSORS','PROGRAMFILES','PROGRAMFILES(X86)','PROGRAMDATA'];
    for (const key of keys) if (process.env[key]) env[key] = process.env[key];
    for (const key of ['HOME','USERPROFILE','APPDATA','LOCALAPPDATA','TEMP','TMP','PATH','CODEX_HOME','CLAUDE_CONFIG_DIR','XDG_CONFIG_HOME']) {
        env[key] = join(root, key);
        await mkdir(env[key]);
    }
    return env;
}

function once(exe, cwd, env, args, input = '') {
    const p = spawnSync(exe, args, {cwd, env, input, windowsHide:true, encoding:'utf8', timeout, maxBuffer:1024*1024});
    assert.ifError(p.error);
    assert.equal(p.signal, null);
    assert(Number.isInteger(p.status));
    return p;
}

async function requestStream(entry, cwd, env) {
    const p = spawn(entry.command, entry.args, { cwd, env, stdio:['pipe','pipe','pipe'], windowsHide:true });
    const done = new Promise((resolveDone, reject) => {
        p.once('error', reject);
        p.once('close', (code, signal) => resolveDone({code, signal}));
    });
    // A failed spawn may signal before the async frame reader observes EOF.
    done.catch(() => {});
    let stderr = '';
    p.stderr.setEncoding('utf8').on('data', data => { stderr = (stderr + data).slice(-8192); });
    let pipeError;
    p.stdin.on('error', e => { pipeError = e; });
    const lines = createInterface({input:p.stdout, crlfDelay:Infinity});
    const frames = lines[Symbol.asyncIterator]();
    const timer = setTimeout(() => p.kill(), timeout);
    let seq = 0;
    const send = obj => p.stdin.write(JSON.stringify({jsonrpc:'2.0', ...obj}) + '\n');
    async function request(method, params) {
        const id = ++seq;
        send({id, method, params});
        const line = await frames.next();
        assert(!line.done, 'early EOF during ' + method + ': ' + stderr);
        const frame = JSON.parse(line.value);
        assert.equal(frame.jsonrpc, '2.0');
        assert.equal(frame.id, id, 'unsolicited or out-of-order stdout');
        return frame;
    }
    try {
        // Read before closing stdin: a server that buffers output until EOF fails.
        const init = (await request('initialize', {protocolVersion:version,capabilities:{},clientInfo:{name:'synthetic-test',version:'1'}})).result;
        assert.equal(init.protocolVersion, version);
        assert.equal(init.serverInfo.name, 'mathbank');
        send({method:'notifications/initialized'});
        const tools = (await request('tools/list', {})).result.tools;
        assert.equal(new Set(tools.map(x=>x.name)).size, 13);
        assert.equal(tools.length, 13);
        assert(tools.every(x=>x.annotations?.readOnlyHint === true));
        assert(tools.some(x=>x.name === 'get_shared_cart'));
        const prompts = (await request('prompts/list', {})).result.prompts;
        assert.equal(prompts.length, 5);
        assert.equal(new Set(prompts.map(x=>x.name)).size, 5);
        const call = async (name, args) => request('tools/call', {name, arguments:args});
        const caps = (await call('get_capabilities', {})).result;
        assert.equal(caps.isError, false);
        assert.equal(caps.structuredContent.total_questions, 0);
        const search = (await call('search_questions', {query:'合成 试题'})).result;
        assert.equal(search.isError, false);
        assert.equal(search.structuredContent.total, 0);
        const cart = (await call('get_shared_cart', {cart_id:'f'.repeat(32)})).result;
        assert.equal(cart.isError, true);
        assert.equal((await call('commit_import', {})).error.code, -32602);
        p.stdin.end();
        assert.equal((await frames.next()).done, true, 'unexpected trailing stdout');
        assert.deepEqual(await done, {code:0,signal:null}, stderr);
        assert.ifError(pipeError);
        assert(!stderr.includes('MathBank startup:'), 'MCP entered desktop startup');
    } finally {
        clearTimeout(timer);
        lines.close();
        if (p.exitCode === null && p.signalCode === null) p.kill();
        await done.catch(() => {});
    }
}

async function test(work, source) {
    const bin = join(work,'单文件 程序');
    const bank = join(work,'我的 合成题库');
    await mkdir(bin);
    const exe = join(bin,'MathBank.exe');
    await copyFile(source, exe, constants.COPYFILE_EXCL);
    const env = await profile(work);
    const create = once(exe, work, env, ['--new-library', bank, '--check']);
    assert.equal(create.status, 0, create.stderr);
    assert.equal(JSON.parse(create.stdout).health.ready, true);
    const db = join(bank, 'math_question_bank.db');
    const before = await digest(db);
    env.MATHBANK_STARTUP_TRACE = '1';
    const unrelated = join(work,'未登记');
    await mkdir(unrelated);
    const sentinel = join(unrelated,'keep.txt');
    await writeFile(sentinel, 'never adopt this directory', {flag:'wx'});
    for (const args of [['mcp'], ['mcp','我的 合成题库'], ['mcp',unrelated], ['mcp-config',unrelated,'codex']]) {
        const denied = once(exe,work,env,args);
        assert.notEqual(denied.status, 0, 'invalid MCP invocation accepted');
        assert.equal(denied.stdout, '', 'refusal must not write non-protocol text to stdout');
        assert(denied.stderr.trim(), 'invalid invocation must provide a diagnostic on stderr');
        assert(!denied.stderr.includes('MathBank startup:'), 'headless operation entered desktop startup');
    }
    assert.deepEqual(await readdir(unrelated), ['keep.txt']);
    assert.equal(await readFile(sentinel,'utf8'), 'never adopt this directory');
    let target;
    for (const client of ['codex','claude-code','claude-desktop','workbuddy']) {
        const result = once(exe,work,env,['mcp-config',bank,client]);
        assert.equal(result.status,0,result.stderr);
        assert(!result.stderr.includes('MathBank startup:'), 'config operation entered desktop startup');
        let entry;
        if (client === 'codex') {
            const lines = result.stdout.trimEnd().split(/\r?\n/);
            assert.equal(lines.length,3);
            assert.equal(lines[0],'[mcp_servers.mathbank]');
            assert(lines[1].startsWith('command = ') && lines[2].startsWith('args = '));
            entry = {command:JSON.parse(lines[1].slice(10)),args:JSON.parse(lines[2].slice(7))};
        } else {
            entry = JSON.parse(result.stdout).mcpServers.mathbank;
        }
        assert.equal(canonical(entry.command), canonical(exe), 'config must target this exact EXE');
        assert.equal(entry.args.length, 2);
        assert.equal(entry.args[0], 'mcp');
        assert.equal(canonical(entry.args[1]), canonical(bank));
        target ??= entry;
    }
    await requestStream(target, work, env);
    const empty = once(exe, work, env, ['mcp',bank]);
    assert.equal(empty.status, 0, empty.stderr);
    assert.equal(empty.stdout,'','empty input must exit silently');
    assert.equal(await digest(db), before);
    assert.deepEqual(await readdir(bin), ['MathBank.exe']);
    for (const key of ['HOME','USERPROFILE','APPDATA','CODEX_HOME','CLAUDE_CONFIG_DIR','XDG_CONFIG_HOME']) {
        assert.deepEqual(await readdir(env[key]), [], 'unexpected configuration write under ' + key);
    }
}

assert.equal(process.platform, 'win32', 'requires Windows');
assert.equal(process.argv.length, 3, 'usage: node mcp_unified_smoke.mjs <MathBank.exe>');
const source = canonical(resolve(process.argv[2]));
const temp = canonical(tmpdir());
const work = await mkdtemp(join(temp, 'mathbank-mcp-'));
try {
    await test(work, source);
    console.log('PASS: one Windows EXE; four config targets; live stdio; 13 read-only tools; five prompts; EOF and access boundaries.');
} finally {
    const fixed = canonical(work);
    assert.equal(dirname(fixed), temp);
    assert(basename(fixed).startsWith('mathbank-mcp-'));
    await rm(fixed, { recursive:true, force:false, maxRetries:5, retryDelay:200 });
}
