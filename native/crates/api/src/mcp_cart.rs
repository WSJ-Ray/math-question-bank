//! Revocable desktop handoff. No HTTP route and no MCP publishing operation.
use mathbank_core::{files, paths::Project};
use mathbank_search::details;
use mathbank_storage::{native_library, readonly::ReadOnlyDatabase};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    fs, io,
    path::PathBuf,
    sync::Mutex,
};
use uuid::Uuid;
const HOURS: i64 = 24;
const MAX_RECORDS: usize = 32;
const MAX_RECORD: u64 = 4 * 1024 * 1024;
const MAX_ITEMS: usize = 200;
const MAX_TEXT: usize = 40_000;
const MISSING: &str = "分享不存在、已撤回、已到期或不属于当前题库";
const STALE: &str = "分享中的原题或知识点已变化，请让老师重新分享";
const UNAVAILABLE: &str = "当前隔离题库的分享暂不可用";
type Result<T> = std::result::Result<T, &'static str>;
static WRITES: Mutex<()> = Mutex::new(());

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShareInput {
    title: String,
    subtitle: String,
    paper_type: String,
    items: Vec<ShareItem>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ShareItem {
    id: i64,
    score: u8,
    paper_number: u16,
    question_type: String,
    original_content: String,
    content_override: Option<String>,
    solution_space_lines: Option<u8>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CartItem {
    id: i64,
    score: u8,
    paper_number: u16,
    question_type: String,
    content_override: Option<String>,
    solution_space_lines: Option<u8>,
    revision: String,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    device_library: String,
    created_at: i64,
    expires_at: i64,
    title: String,
    subtitle: String,
    paper_type: String,
    items: Vec<CartItem>,
}
pub struct Prepared(Record);

fn words(s: &str, n: usize) -> bool {
    s.chars().count() <= n && !s.chars().any(char::is_control)
}
fn question(s: &str) -> bool {
    !s.trim().is_empty()
        && s.chars().count() <= MAX_TEXT
        && !s
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
}
fn format(s: &str) -> bool {
    matches!(s, "exam" | "exam_19" | "quiz")
}

fn valid_token(s: &str) -> bool {
    s.len() == 32
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn directory(root: &Project, create: bool) -> io::Result<PathBuf> {
    let dir = root.state().join("mcp-shared-carts");
    files::descend(root.root(), &dir, create)?;
    Ok(dir)
}

fn database(root: &Project) -> Result<ReadOnlyDatabase> {
    native_library::verify(root).map_err(|_| UNAVAILABLE)?;
    files::open(&root.database()).map_err(|_| UNAVAILABLE)?;
    ReadOnlyDatabase::open(root.database()).map_err(|_| UNAVAILABLE)
}

fn hydrate(root: &Project, ids: &[i64]) -> Result<Vec<Value>> {
    let db = database(root)?;
    let settings = match root.custom_metadata().symlink_metadata() {
        Ok(_) => serde_json::from_slice::<Value>(
            &files::read(&root.custom_metadata(), 4 * 1024 * 1024).map_err(|_| UNAVAILABLE)?,
        )
        .map_err(|_| UNAVAILABLE)?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => json!({"curriculum_version":"A"}),
        Err(_) => return Err(UNAVAILABLE),
    };
    let active = settings["curriculum_version"].as_str().ok_or(UNAVAILABLE)?;
    let mut all = Vec::new();
    for chunk in ids.chunks(100) {
        // Use a single read snapshot; load no asset files. Project the response
        // explicitly below rather than relaying this teacher-side view.
        let mut part = details::get_questions(
            db.connection(),
            chunk,
            "teaching",
            false,
            active,
            active,
            true,
        )
        .map_err(|_| UNAVAILABLE)?;
        let items = part["items"].as_array_mut().ok_or(UNAVAILABLE)?;
        if items.len() != chunk.len() {
            return Err(STALE);
        }
        all.append(items);
    }
    Ok(all)
}

fn digest(data: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(data.as_ref()))
}

fn revision(q: &Value) -> String {
    digest(
        json!({
            "row":q["revision_sha256"],
            "points":q["knowledge_points"],
            "curriculum":q["curriculum_mappings"],
            "active_version":q["active_version_code"]
        })
        .to_string(),
    )
}

fn validate(record: &Record, root: &Project) -> Result<()> {
    let now = chrono::Utc::now().timestamp();
    if record.device_library != root.instance_id().map_err(|_| UNAVAILABLE)?
        || record.created_at > now
        || record.expires_at != record.created_at.saturating_add(HOURS * 3600)
        || record.expires_at <= now
        || !words(&record.title, 200)
        || record.title.trim().is_empty()
        || !words(&record.subtitle, 200)
        || !format(&record.paper_type)
        || !(1..=MAX_ITEMS).contains(&record.items.len())
    {
        return Err(MISSING);
    }
    let mut ids = HashSet::new();
    if record.items.iter().any(|i| {
        i.id < 1
            || !ids.insert(i.id)
            || i.score > 100
            || !(1..=250).contains(&i.paper_number)
            || !words(&i.question_type, 100)
            || i.question_type.is_empty()
            || i.content_override.as_deref().is_some_and(|s| !question(s))
            || i.solution_space_lines.is_some_and(|n| n > 51)
            || i.revision.len() != 64
    }) {
        return Err(MISSING);
    }
    Ok(())
}

fn recheck(record: &Record, root: &Project) -> Result<Vec<Value>> {
    let ids: Vec<_> = record.items.iter().map(|i| i.id).collect();
    let questions = hydrate(root, &ids)?;
    if record
        .items
        .iter()
        .zip(&questions)
        .any(|(i, q)| q["id"] != i.id || i.revision != revision(q))
    {
        return Err(STALE);
    }
    Ok(questions)
}

pub fn prepare(root: &Project, input: ShareInput) -> Result<Prepared> {
    if !(1..=MAX_ITEMS).contains(&input.items.len())
        || !words(&input.title, 200)
        || !words(&input.subtitle, 200)
        || !format(&input.paper_type)
    {
        return Err("请核对卷名、题型或题目数量");
    }
    let mut seen = HashSet::new();
    let mut input_bytes: usize = 0;
    for i in &input.items {
        input_bytes = input_bytes.saturating_add(
            i.original_content.len() + i.content_override.as_deref().map_or(0, str::len),
        );
        if i.id < 1
            || !seen.insert(i.id)
            || i.score > 100
            || !(1..=250).contains(&i.paper_number)
            || !question(&i.original_content)
            || i.solution_space_lines.is_some_and(|n| n > 51)
            || i.content_override.as_deref().is_some_and(|s| !question(s))
        {
            return Err("卷面分值、题号或题文无效；请刷新后再试");
        }
    }
    if input_bytes as u64 > MAX_RECORD {
        return Err("卷面太长，请减少本次分享范围");
    }
    let ids: Vec<_> = input.items.iter().map(|i| i.id).collect();
    let current = hydrate(root, &ids)?;
    let mut items = Vec::new();
    for (i, q) in input.items.into_iter().zip(current) {
        if q["id"] != i.id
            || q["question_type"] != i.question_type
            || q["content"] != i.original_content
        {
            return Err(STALE);
        }
        items.push(CartItem {
            id: i.id,
            score: i.score,
            paper_number: i.paper_number,
            question_type: i.question_type,
            content_override: i.content_override,
            solution_space_lines: i.solution_space_lines,
            revision: revision(&q),
        });
    }
    let now = chrono::Utc::now().timestamp();
    let record = Record {
        device_library: root.instance_id().map_err(|_| UNAVAILABLE)?,
        created_at: now,
        expires_at: now + HOURS * 3600,
        title: input.title,
        subtitle: input.subtitle,
        paper_type: input.paper_type,
        items,
    };
    validate(&record, root)?;
    Ok(Prepared(record))
}

impl Prepared {
    pub fn dialog(&self) -> String {
        format!(
            "将「{}」的 {} 道卷面题文、分值、来源与考点暂存给本机 MCP 助手查看？\n\n编号 24 小时有效，可随时撤回。不会自动发给模型；请只把编号交给你信任的助手。助手可能将取得的题文发送给其模型服务。\n\n不分享答案、解析或评析，不保存试卷。",
            self.0.title, self.0.items.len(),
        )
    }
}

fn read_record(dir: &std::path::Path, id: &str) -> Result<(Record, Vec<u8>)> {
    if !valid_token(id) {
        return Err(MISSING);
    }
    let bytes = files::read(&dir.join(format!("{id}.json")), MAX_RECORD).map_err(|_| MISSING)?;
    let record = serde_json::from_slice(&bytes).map_err(|_| MISSING)?;
    Ok((record, bytes))
}

fn summary(r: &Record, id: &str) -> Value {
    json!({
        "cart_id":id,"title":r.title,"count":r.items.len(),"expires":expiry(r),
        "total_score": r.items.iter().map(|i|u64::from(i.score)).sum::<u64>()
    })
}
fn expiry(r: &Record) -> Option<String> {
    chrono::DateTime::<chrono::Utc>::from_timestamp(r.expires_at, 0).map(|d| d.to_rfc3339())
}

// Only the command which showed the native confirmation calls this function.
pub fn publish(root: &Project, formatted: Prepared) -> Result<Value> {
    let _gate = WRITES.lock().map_err(|_| UNAVAILABLE)?;
    let Prepared(record) = formatted;
    validate(&record, root)?;
    recheck(&record, root)?;
    let data = serde_json::to_vec(&record).map_err(|_| UNAVAILABLE)?;
    if data.len() as u64 > MAX_RECORD {
        return Err("卷面太长，请减少本次分享范围");
    }
    let dir = directory(root, true).map_err(|_| UNAVAILABLE)?;
    let mut count = 0;
    for file in fs::read_dir(&dir).map_err(|_| UNAVAILABLE)? {
        let file = file.map_err(|_| UNAVAILABLE)?;
        let name = file.file_name().to_string_lossy().into_owned();
        if let Some(id) = name.strip_suffix(".json").filter(|s| valid_token(s)) {
            // Delete only this app's expired, well-formed records from this bank.
            if read_record(&dir, id).is_ok_and(|(r, _)| {
                r.device_library == record.device_library
                    && r.expires_at <= record.created_at
                    && r.expires_at == r.created_at.saturating_add(HOURS * 3600)
            }) {
                fs::remove_file(file.path()).map_err(|_| UNAVAILABLE)?;
            } else {
                count += 1;
            }
        }
        if count >= MAX_RECORDS {
            return Err("已有分享达到上限，请撤回一些旧分享");
        }
    }
    let id = Uuid::new_v4().simple().to_string();
    files::atomic(&dir.join(format!("{id}.json")), &data, false).map_err(|_| UNAVAILABLE)?;
    Ok(summary(&record, &id))
}

pub fn list(root: &Project) -> Result<Value> {
    native_library::verify(root).map_err(|_| UNAVAILABLE)?;
    let dir = match directory(root, false) {
        Ok(p) => p,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(json!([])),
        Err(_) => return Err(UNAVAILABLE),
    };
    let mut found = Vec::new();
    for file in fs::read_dir(&dir)
        .map_err(|_| UNAVAILABLE)?
        .take(MAX_RECORDS * 4)
    {
        let file = file.map_err(|_| UNAVAILABLE)?;
        let name = file.file_name();
        if let Some(id) = name.to_str().and_then(|s| s.strip_suffix(".json")) {
            if let Ok((item, _)) = read_record(&dir, id) {
                if validate(&item, root).is_ok() {
                    found.push((item.created_at, summary(&item, id)));
                }
            }
        }
    }
    found.sort_by_key(|(time, _)| std::cmp::Reverse(*time));
    Ok(json!(found.into_iter().map(|(_, v)| v).collect::<Vec<_>>()))
}

pub fn revoke(root: &Project, id: &str) -> Result<Value> {
    let _gate = WRITES.lock().map_err(|_| UNAVAILABLE)?;
    native_library::verify(root).map_err(|_| UNAVAILABLE)?;
    let dir = directory(root, false).map_err(|_| MISSING)?;
    let (record, _) = read_record(&dir, id)?;
    validate(&record, root)?;
    fs::remove_file(dir.join(format!("{id}.json"))).map_err(|_| UNAVAILABLE)?;
    Ok(json!({"revoked":true}))
}

fn fields(q: &Value, item: &CartItem, stem: &str) -> Value {
    json!({
        "id":item.id,"seq_num":q["seq_num"],"difficulty":q["difficulty"],"question_type":item.question_type,
        "source":q["source"],"knowledge_points":q["knowledge_points"],"score":item.score,
        "original_has_answer":q["has_answer"],"original_has_images":q["has_images"],
        "has_content_override":item.content_override.is_some(),"content":stem,
        "solution_space_lines":item.solution_space_lines
    })
}

pub fn read(root: &Project, id: &str, page: usize, size: usize, offset: usize) -> Result<Value> {
    if page == 0
        || page > 10_000_000
        || !(1..=10).contains(&size)
        || offset > MAX_TEXT
        || (offset > 0 && size != 1)
    {
        return Err("分页参数不正确；长题请按单题位置续读");
    }
    let dir = directory(root, false).map_err(|_| MISSING)?;
    let (record, before) = read_record(&dir, id)?;
    validate(&record, root)?;
    let qs = recheck(&record, root)?;
    let start = (page - 1) * size;
    let mut groups = BTreeMap::<&str, Vec<usize>>::new();
    let mut stems = BTreeMap::<String, Vec<usize>>::new();
    let mut difficulty = BTreeMap::<&str, usize>::new();
    let mut types = BTreeMap::<&str, usize>::new();
    let mut point_counts = BTreeMap::<(&str, &str), (&str, usize)>::new();
    let mut no_answer = Vec::new();
    let mut no_main = Vec::new();
    let mut overrides = Vec::new();
    let mut view = Vec::new();
    for ((index, item), q) in record.items.iter().enumerate().zip(&qs) {
        let p = index + 1;
        let raw = item
            .content_override
            .as_deref()
            .or_else(|| q["content"].as_str())
            .ok_or(STALE)?;
        *difficulty
            .entry(q["difficulty"].as_str().unwrap_or("未标难度"))
            .or_default() += 1;
        *types.entry(&item.question_type).or_default() += 1;
        if q["has_answer"] != true {
            no_answer.push(p);
        }
        if item.content_override.is_some() {
            overrides.push(p);
        }
        if let Some(g) = q["association_group_id"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
        {
            groups.entry(g).or_default().push(p);
        }
        stems.entry(digest(raw)).or_default().push(p);
        let mut main = false;
        for point in q["knowledge_points"].as_array().into_iter().flatten() {
            if let (Some(code), Some(role), Some(name)) = (
                point["code"].as_str(),
                point["role"].as_str(),
                point["name"].as_str(),
            ) {
                point_counts.entry((code, role)).or_insert((name, 0)).1 += 1;
                main |= role == "main";
            }
        }
        if !main {
            no_main.push(p);
        }
        if index < start || index >= start + size {
            continue;
        }
        let take = if size == 1 { 24_000 } else { 3_000 };
        let chars = raw.chars().count();
        if offset > 0 && offset >= chars {
            return Err("续读位置已超过题文长度");
        }
        let text: String = raw.chars().skip(offset).take(take).collect();
        let mut info = fields(q, item, &text);
        info["position"] = p.into();
        info["paper_number"] = item.paper_number.into();
        info["next_content_offset"] = json!((offset + take < chars).then_some(offset + take));
        view.push(info);
    }
    if offset > 0 && view.is_empty() {
        return Err("续读位置没有对应题目");
    }
    let points_total = point_counts.len();
    let mut points = point_counts.into_iter().collect::<Vec<_>>();
    points.sort_by_key(|(_, (_, count))| std::cmp::Reverse(*count));
    let points=points.into_iter().take(80).map(|((code,role),(name,count))|json!({"code":code,"role":role,"name":name,"count":count})).collect::<Vec<_>>();
    let total = record.items.len();
    // Ensure withdraw/replace during the snapshot lookup cannot silently win.
    let (after_record, after) = read_record(&dir, id)?;
    if before != after {
        return Err(MISSING);
    }
    validate(&after_record, root)?;
    Ok(json!({
        "title":record.title,"subtitle":record.subtitle,"paper_type":record.paper_type,"expires":expiry(&record),
        "total":total,"total_score":record.items.iter().map(|i|u64::from(i.score)).sum::<u64>(),"items":view,
        "page":page,"page_size":size,"next_page":(start+size<total).then_some(page+1),
        "summary":{
            "type_counts":types,"difficulty_counts":difficulty,"point_counts":points,
            "point_counts_truncated":points_total>80,"missing_main_positions":no_main,
            "original_without_answer_positions":no_answer,"overridden_positions":overrides,
            "same_stem_positions":stems.into_values().filter(|v|v.len()>1).collect::<Vec<_>>(),
            "related_positions":groups.into_values().filter(|v|v.len()>1).collect::<Vec<_>>()
        },
        "note":"卷面题文来自老师确认过的分享。改写题的原答案、考点和原配图只供核对，不应直接套用。"
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bank(base: &std::path::Path, name: &str) -> Project {
        let p = native_library::create(&base.join(name)).unwrap();
        let db = rusqlite::Connection::open(p.database()).unwrap();
        db.execute_batch(include_str!("../../storage/src/schema16.sql"))
            .unwrap();
        db.execute_batch(
            "PRAGMA user_version=16;
            INSERT INTO questions(id,display_order,content,question_type,difficulty,answer_markdown,review,usage_count,source)
            VALUES(81,1,'Original prompt','single_choice','normal','HIDDEN_ANSWER','HIDDEN_REVIEW',0,'fixture');",
        ).unwrap();
        p
    }

    fn input(text: &str, edited: Option<&str>) -> ShareInput {
        serde_json::from_value(json!({
            "title":"Synthetic","subtitle":"","paper_type":"exam","items":[{
                "id":81,"score":0,"paper_number":1,"question_type":"single_choice","original_content":text,
                "content_override":edited,"solution_space_lines":4
            }]})).unwrap()
    }

    #[test]
    fn read_is_scoped_and_revoke_does_not_modify_questions() {
        let temp = tempfile::tempdir().unwrap();
        let a = bank(temp.path(), "a");
        let b = bank(temp.path(), "b");
        assert!(prepare(&a, input("outdated prompt", None)).is_err());
        let prepared = prepare(
            &a,
            input("Original prompt", Some("Only current exam wording")),
        )
        .unwrap();
        assert!(list(&a).unwrap().as_array().unwrap().is_empty());
        let record = publish(&a, prepared).unwrap();
        let id = record["cart_id"].as_str().unwrap();
        let result = read(&a, id, 1, 1, 0).unwrap();
        assert_eq!(result["items"][0]["score"], 0);
        assert_eq!(result["items"][0]["content"], "Only current exam wording");
        assert_eq!(result["items"][0]["solution_space_lines"], 4);
        assert_eq!(result["items"][0]["has_content_override"], true);
        assert!(!result.to_string().contains("HIDDEN"));
        assert_eq!(
            read(&a, id, 1, 1, 5).unwrap()["items"][0]["content"],
            "current exam wording"
        );
        assert!(read(&a, id, 1, 2, 5).is_err());
        assert!(read(&b, id, 1, 1, 0).is_err());
        let file = format!("{id}.json");
        fs::copy(
            directory(&a, false).unwrap().join(&file),
            directory(&b, true).unwrap().join(&file),
        )
        .unwrap();
        assert!(read(&b, id, 1, 1, 0).is_err());
        assert!(read(&a, "../target", 1, 1, 0).is_err());
        revoke(&a, id).unwrap();
        assert!(read(&a, id, 1, 1, 0).is_err());
        let db = rusqlite::Connection::open(a.database()).unwrap();
        assert_eq!(
            db.query_row("SELECT sum(usage_count) FROM questions", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
        assert_eq!(
            db.query_row("SELECT count(*) FROM papers", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
    }

    #[test]
    fn changed_original_rejects_pending_confirmation_and_existing_share() {
        let temp = tempfile::tempdir().unwrap();
        let p = bank(temp.path(), "c");
        let recorded = publish(&p, prepare(&p, input("Original prompt", None)).unwrap()).unwrap();
        let id = recorded["cart_id"].as_str().unwrap();
        let pending = prepare(&p, input("Original prompt", None)).unwrap();
        let db = rusqlite::Connection::open(p.database()).unwrap();
        db.execute("UPDATE questions SET source='changed' WHERE id=81", [])
            .unwrap();
        drop(db);
        assert_eq!(read(&p, id, 1, 1, 0).unwrap_err(), STALE);
        assert_eq!(publish(&p, pending).unwrap_err(), STALE);
        // Even stale but valid handoffs remain revocable.
        revoke(&p, id).unwrap();
    }

    #[test]
    fn expired_record_cannot_be_read_or_listed() {
        let temp = tempfile::tempdir().unwrap();
        let p = bank(temp.path(), "d");
        let Prepared(mut old) = prepare(&p, input("Original prompt", None)).unwrap();
        old.created_at -= HOURS * 3600 + 1;
        old.expires_at -= HOURS * 3600 + 1;
        let id = Uuid::new_v4().simple().to_string();
        let dir = directory(&p, true).unwrap();
        files::atomic(
            &dir.join(format!("{id}.json")),
            &serde_json::to_vec(&old).unwrap(),
            false,
        )
        .unwrap();
        assert_eq!(read(&p, &id, 1, 1, 0).unwrap_err(), MISSING);
        assert!(list(&p).unwrap().as_array().unwrap().is_empty());
    }
}
