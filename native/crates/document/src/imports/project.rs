//! Bound the supported source-only subset of LaTeX projects. The archive stays
//! in memory: no extraction, filesystem lookup, subprocesses, or model calls.
use super::*;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Cursor, Read},
};
use zip::{CompressionMethod, ZipArchive};

const MAX_ARCHIVE: usize = 16 << 20;
const MAX_FILES: usize = 512;
const MAX_DEPTH: usize = 24;
const MAX_VISITS: usize = 512;

fn is_tex(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("tex"))
}

fn valid_name(name: &str) -> bool {
    name.len() <= 512
        && !name.chars().any(char::is_control)
        && !name.contains(['\\', ':', '%', '#', '{', '}', '$', '~', '<', '>', '"'])
        && name
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

fn parent(name: &str) -> &str {
    name.rsplit_once('/').map_or("", |(dir, _)| dir)
}

fn join(dir: &str, file: &str) -> String {
    if dir.is_empty() {
        file.to_owned()
    } else {
        format!("{dir}/{file}")
    }
}

fn archive_sources(bytes: &[u8], limit: usize) -> Result<BTreeMap<String, String>, String> {
    if bytes.len() > MAX_ARCHIVE {
        return Err("LaTeX 工程 ZIP 超过大小上限。".into());
    }
    // Bound ZIP's directory allocation before constructing the ZIP reader.
    // No ZIP64 or multi-disk archive is needed within these limits.
    let tail = bytes.len().saturating_sub(65_557);
    let end = bytes[tail..]
        .windows(4)
        .rposition(|signature| signature == b"PK\x05\x06")
        .map(|pos| pos + tail)
        .ok_or("无法读取 LaTeX 工程 ZIP。")?;
    let record = bytes.get(end..end + 22).ok_or("ZIP 目录不完整。")?;
    let count = u16::from_le_bytes([record[10], record[11]]) as usize;
    let central_size =
        u32::from_le_bytes([record[12], record[13], record[14], record[15]]) as usize;
    let central_offset =
        u32::from_le_bytes([record[16], record[17], record[18], record[19]]) as usize;
    if record[4..8] != [0; 4]
        || record[8..10] != record[10..12]
        || !(1..=MAX_FILES).contains(&count)
        || central_offset.checked_add(central_size) != Some(end)
        || end + 22 + u16::from_le_bytes([record[20], record[21]]) as usize != bytes.len()
    {
        return Err("ZIP 目录格式不受支持，或文件数量超过上限。".into());
    }

    let mut zip = ZipArchive::new(Cursor::new(bytes)).map_err(|_| "无法读取 LaTeX 工程 ZIP。")?;
    if zip.offset() != 0
        || zip.len() != count
        || zip.central_directory_start() != central_offset as u64
    {
        return Err("ZIP 目录与原件不一致，或存在重复条目。".into());
    }
    let mut sources = BTreeMap::new();
    let mut seen = BTreeSet::new();
    let mut remaining = limit;
    let mut decoded_remaining = limit;
    for index in 0..count {
        let (name, size) = {
            let member = zip.by_index_raw(index).map_err(|_| "无效的 ZIP 条目。")?;
            let name = member.name().strip_suffix('/').unwrap_or(member.name());
            let mode = if member.is_dir() { 0o040000 } else { 0o100000 };
            if !valid_name(name)
                || member.encrypted()
                || member.is_symlink()
                || member.unix_mode().is_some_and(|value| {
                    let file_type = value & 0o170000;
                    file_type != 0 && file_type != mode
                })
                || !seen.insert(name.to_lowercase())
            {
                return Err("ZIP 含非法、同名或不受支持的条目。".into());
            }
            if member.is_dir() || !is_tex(name) {
                continue;
            }
            if !matches!(
                member.compression(),
                CompressionMethod::Stored | CompressionMethod::Deflated
            ) || member.size() > remaining as u64
            {
                return Err("TeX 文件解包后超过源码上限，或压缩方式不受支持。".into());
            }
            (name.to_owned(), member.size() as usize)
        };
        let mut raw = Vec::new();
        zip.by_index(index)
            .map_err(|_| "无法读取 ZIP 内的 TeX 文件。")?
            .take(size as u64 + 1)
            .read_to_end(&mut raw)
            .map_err(|_| "ZIP 内的 TeX 文件损坏。")?;
        if raw.len() != size {
            return Err("核对 ZIP 文件大小失败。".into());
        }
        remaining -= size;
        let (decoded, _) = decode(&raw).ok_or("无法识别工程中 TeX 文件的编码。")?;
        if decoded.contains('\0') {
            return Err("TeX 文件含空字符，请核对编码。".into());
        }
        let text = normalize(&decoded, Format::Tex, decoded_remaining)?;
        decoded_remaining -= text.len();
        sources.insert(name, text);
    }
    Ok(sources)
}

fn entry(sources: &BTreeMap<String, String>) -> Result<&str, String> {
    let mains: Vec<_> = sources
        .keys()
        .filter(|name| {
            name.rsplit('/')
                .next()
                .is_some_and(|base| base.eq_ignore_ascii_case("main.tex"))
        })
        .collect();
    match mains.as_slice() {
        [main] => return Ok(main.as_str()),
        [] => (),
        _ => return Err("工程包含多个 main.tex，无法确定试卷。".into()),
    }
    if sources.len() == 1 {
        return Ok(sources.keys().next().unwrap().as_str());
    }
    let root = re!(r"\\begin\s*\{document\}");
    let mut candidate = None;
    for (name, source) in sources {
        let view = scan::inspect(source, Format::Tex)?.prose;
        if root.is_match(&view) && candidate.replace(name.as_str()).is_some() {
            return Err("工程有多个候选主文件，请保留一个 main.tex。".into());
        }
    }
    candidate.ok_or_else(|| "无法确定主文件，请保留一个 main.tex。".into())
}

fn active(pattern: &regex::Regex, source: &str) -> bool {
    pattern
        .find_iter(source)
        .any(|matched| !scan::escaped(source, matched.start()))
}

struct Expansion<'a> {
    sources: &'a BTreeMap<String, String>,
    root: &'a str,
    stack: Vec<&'a str>,
    files: Vec<&'a str>,
    visits: usize,
    scanned: usize,
    limit: usize,
    output: String,
}

impl<'a> Expansion<'a> {
    fn emit(&mut self, text: &str) -> Result<(), String> {
        if text.len() > self.limit.saturating_sub(self.output.len()) {
            return Err("展开后的 LaTeX 源码超过文本上限。".into());
        }
        self.output.push_str(text);
        Ok(())
    }

    fn expand(&mut self, name: &'a str) -> Result<(), String> {
        if self.stack.contains(&name) {
            return Err(format!("LaTeX 子文件循环引用：{name}"));
        }
        let sources = self.sources;
        let source = &sources[name];
        self.visits += 1;
        self.scanned = self.scanned.saturating_add(source.len());
        if self.visits > MAX_VISITS
            || self.stack.len() >= MAX_DEPTH
            || self.scanned > self.limit.saturating_mul(2)
        {
            return Err("LaTeX 引用层级、次数或处理量超过上限。".into());
        }
        let view = scan::inspect(source, Format::Tex)?;
        if !view.issues.is_empty() || !view.images.is_empty() {
            return Err("首阶段仅支持标记完整、无需配图的 LaTeX 工程；已保留原件。".into());
        }
        let includes = re!(r"\\(?:input|include)\b");
        let unsupported = re!(
            r"\\(?:subfile|import|subimport|inputfrom|includefrom|includeonly|endinput|InputIfFileExists|IfFileExists|graphicspath|catcode|csname|if[A-Za-z@]*|else|fi)\b|\\begin\s*\{comment\}"
        );
        if active(unsupported, &view.prose)
            || view.math.iter().any(|span| {
                active(includes, &source[span.clone()])
                    || active(unsupported, &source[span.clone()])
            })
            || (!self.stack.is_empty()
                && active(re!(r"\\(?:begin|end)\s*\{document\}"), &view.prose))
        {
            return Err("工程含动态引用、子文件另立 document，或当前不支持的控制指令。".into());
        }
        self.stack.push(name);
        if !self.files.contains(&name) {
            self.files.push(name);
        }
        let directive = re!(r"^[ \t]*\\(?:input|include)[ \t]*\{([^{}\n]+)\}[ \t\x01]*$");
        let mut braces = 0;
        for (line, visible) in source
            .split_inclusive('\n')
            .zip(view.prose.split_inclusive('\n'))
        {
            if let Some(reference) = directive
                .captures(visible.trim_end_matches('\n'))
                .and_then(|capture| capture.get(1))
            {
                let file = &line[reference.start()..reference.end()];
                if braces != 0 || !valid_name(file) || file.trim() != file {
                    return Err("LaTeX 工程只接受独立行上的静态相对路径。".into());
                }
                let file = if is_tex(file) {
                    file.to_owned()
                } else {
                    format!("{file}.tex")
                };
                let local = join(parent(name), &file);
                let root = join(self.root, &file);
                let child = match (sources.get_key_value(&local), sources.get_key_value(&root)) {
                    (Some((a, _)), Some((b, _))) if a != b => {
                        return Err(format!("无法确定同名子文件：{file}"));
                    }
                    (Some((name, _)), _) | (_, Some((name, _))) => name.as_str(),
                    _ => return Err(format!("ZIP 内找不到所引用的子文件：{file}")),
                };
                let before = self.output.len();
                self.expand(child)?;
                if self.output.len() == before || !self.output.ends_with('\n') {
                    self.emit("\n")?;
                }
            } else {
                if active(includes, visible) {
                    return Err("请将静态 \\input{…} 或 \\include{…} 放在独立行。".into());
                }
                for (offset, byte) in visible.bytes().enumerate() {
                    if matches!(byte, b'{' | b'}') && !scan::escaped(visible, offset) {
                        braces += if byte == b'{' { 1 } else { -1 };
                        if braces < 0 {
                            return Err("子文件间不能跨越未配对的花括号。".into());
                        }
                    }
                }
                self.emit(line)?;
            }
        }
        if braces != 0 {
            return Err("子文件间不能跨越未配对的花括号。".into());
        }
        self.stack.pop();
        Ok(())
    }
}

/// Generate review cards, never execute HTML/TeX or open files by archive path.
/// The calling queue remains responsible for retaining the exact ZIP bytes.
pub fn draft_tex_archive(bytes: &[u8], title: &str, limit: usize) -> Result<Value, String> {
    let sources = archive_sources(bytes, limit)?;
    let main = entry(&sources)?;
    let mut state = Expansion {
        sources: &sources,
        root: parent(main),
        stack: Vec::new(),
        files: Vec::new(),
        visits: 0,
        scanned: 0,
        limit,
        output: String::new(),
    };
    state.expand(main)?;
    let mut result = draft(Format::Tex, &state.output, title, &BTreeMap::new(), limit)?;
    let diagnostics = &mut result["tex_diagnostics"];
    diagnostics["tex_project"] =
        json!({"entry": main, "files": state.files, "visits": state.visits});
    if state.files.len() < sources.len() {
        if let Some(warnings) = diagnostics["warnings"].as_array_mut() {
            warnings.push(json!("未引用的 TeX 文件不参与拆题；可在原件 ZIP 中查看。"));
        }
    }
    Ok(result)
}
