// Optional real compiler probe; never called by the app or source-only CI.
// Run from any directory: node native/validation/v4_paper_component_smoke.mjs
import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';

const home = mkdtempSync(join(tmpdir(), 'mathbank-v4-paper-smoke-'));
const env = Object.fromEntries(
    ['SystemRoot','WINDIR','SystemDrive','PATH','TEMP','TMP','LANG','LC_ALL']
        .filter(k => process.env[k]).map(k => [k,process.env[k]])
);
Object.assign(env, {HOME:home, USERPROFILE:home, openin_any:'p', openout_any:'p', shell_escape:'f'});

function run(cwd, tool, ...args) {
    const result = spawnSync(tool, args, {
        cwd, env: {...env, TEXMFOUTPUT:cwd}, encoding:'utf8', timeout:20000, windowsHide:true
    });
    if (result.error) throw new Error(ktool(tool, result.error.code));
    if (result.status !== 0) {
        const line = (result.stderr + '\n' + result.stdout).split('\n')
            .find(l => /could not|cannot|can't find|not found|! |error/i.test(l));
        throw new Error(ktool(tool, line || 'exit ' + result.status));
    }
    return result.stdout;
}
function ktool(tool, detail) {
    return tool + ': ' + detail;
}
const results = {};
function check(label, test) {
    const dir = join(home, label);
    mkdirSync(dir);
    try {test(dir); results[label] = {ok:true};}
    catch (error) {results[label] = {ok:false, reason:error.message};}
}
const token = 'MATHBANK V4 SYNTHETIC';
const begin = String.raw`\documentclass[UTF8,fontset=fandol,10pt]{ctexart}
\usepackage[a4paper,margin=20mm]{geometry}
\usepackage{adjustbox,array,tabularx,booktabs,hyperref}
\tracinglostchars=3
\begin{document}
`;
try {
    check('paper-pdf', dir => {
        // Same restricted compiler flags and class as native paper rendering.
        writeFileSync(join(dir,'main.tex'), begin + token + String.raw`，合成试卷 $x^2+1=2$。\end{document}`);
        for (let i = 0; i < 2; i++) {
            run(dir, 'xelatex', '-no-shell-escape','-interaction=nonstopmode','-halt-on-error','main.tex');
        }
        assert.doesNotMatch(readFileSync(join(dir,'main.log'),'utf8'), /Missing character:/);
        const pdf = readFileSync(join(dir,'main.pdf'));
        assert.equal(pdf.subarray(0,5).toString(), '%PDF-');
        assert.match(pdf.subarray(-16).toString(), /%%EOF\s*$/);
        assert.match(run(dir,'pdftotext','main.pdf','-'), /MATHBANK V4 SYNTHETIC/);
        run(dir,'pdftoppm','-f','1','-l','1','-r','72','-png','main.pdf','page');
        assert.equal(readFileSync(join(dir,'page-1.png')).subarray(0,8).toString('hex'), '89504e470d0a1a0a');
    });
    check('word-docx', dir => {
        const ast = {'pandoc-api-version':[1,23,1,1], meta:{lang:{t:'MetaString',c:'zh-CN'}},
            blocks:[{t:'Para',c:[{t:'Str',c:token},{t:'Space'},{t:'Math',c:[{t:'InlineMath'},'x^2+1=2']}]}]};
        writeFileSync(join(dir,'document.json'), JSON.stringify(ast));
        // Keep the application's sandbox; a non-sandbox conversion is not evidence.
        run(dir,'pandoc','--from=json','--to=docx','--sandbox','--resource-path=.','-o','document.docx','document.json');
        const xml = run(dir,'unzip','-p','document.docx','word/document.xml');
        assert.match(xml,/MATHBANK V4 SYNTHETIC/);
        assert.match(xml,/<m:oMath[ >]/);
    });
    console.log(JSON.stringify(results,null,2));
    if (Object.values(results).some(result => !result.ok)) process.exitCode = 1;
} finally {
    rmSync(home,{recursive:true,force:true});
}
