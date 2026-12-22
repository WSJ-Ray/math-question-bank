//! Isolated subset of MathBank Link v1 library messaging. No process, socket,
//! filesystem API, desktop token, model call, or web route exists here.
use mathbank_search::{
    details::sequence_map,
    reader::{Query, SearchRule},
    web,
};
use rusqlite::Connection;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

const MAX_INPUT: usize = 128 * 1024;
const MAX_REPLY: usize = 2 * 1024 * 1024;
const MAX_RECEIPTS: usize = 32;
type Result<T> = std::result::Result<T, &'static str>;

#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
pub enum Scope {
    Sample,
    Read,
    Paper,
}

impl Scope {
    fn from_wire(name: &str) -> Result<Self> {
        match name {
            "sample" => Ok(Self::Sample),
            "read" => Ok(Self::Read),
            "paper" | "edit" | "ocr" => Ok(Self::Paper),
            _ => Err("forbidden"),
        }
    }
}

/// Supplied by a future verified supervisor from its live, library-specific
/// device grant, never synthesized from incoming JSON. Not a proof of pairing
/// by itself; do not use this module as a transport or authentication service.
pub struct ApprovedDevice<'a> {
    pub pairing: &'a str,
    pub scope: Scope,
}

#[derive(Clone, Copy)]
pub struct NativeReader<'a> {
    db: &'a Connection,
    active: &'a str,
}

impl<'a> NativeReader<'a> {
    /// Pass only the active project's existing connection. This module issues
    /// queries only; it takes no path, connection string or SQL from the phone.
    pub fn new(db: &'a Connection, active: &'a str) -> Result<Self> {
        if !["A", "B", "S", "H", "N", "X"].contains(&active) {
            return Err("invalid");
        }
        Ok(Self { db, active })
    }

    fn config(&self) -> Value {
        json!({
            "version": self.active, "types": [], "difficulty": [], "curriculum": {},
            "keyword_rules": {"limit": 8, "length": 64}
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Frame {
    kind: String,
    seq: u64,
    pairing: String,
    scope: String,
    body: Body,
}

fn empty_object() -> Value {
    json!({})
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Body {
    action: String,
    #[serde(default = "empty_object")]
    data: Value,
    request: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Search {
    q: String,
    qtype: String,
    difficulty: String,
    source: String,
    compulsory: String,
    chapter: String,
    knowledge: String,
    point: String,
    page: Option<u32>,
    rules: Vec<SearchRule>,
    home: bool,
    expand: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Detail {
    id: Option<i64>,
    sequence: Option<i64>,
    #[serde(default, rename = "picture")]
    _picture: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Basket {
    ids: Vec<i64>,
}

#[derive(Deserialize, Serialize, Clone, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
struct Entry {
    id: i64,
    score: u8,
}

#[derive(Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Stage {
    title: String,
    #[serde(default)]
    subtitle: String,
    paper_type: String,
    revision: u32,
    questions: Vec<Entry>,
}

struct Accepted {
    original: Stage,
    staged: Value,
}

pub struct Session<'a> {
    source: NativeReader<'a>,
    pairing: String,
    revision: u32,
    draft: Option<Value>,
    // Never evict an accepted request; a full test session refuses new writes.
    receipts: HashMap<String, Accepted>,
}

fn key(s: &str) -> bool {
    s.len() == 32
        && s.bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

fn valid_text(s: &str, max: usize) -> bool {
    s.chars().count() <= max && !s.chars().any(char::is_control)
}

fn valid_id(n: i64) -> bool {
    (1..=i64::from(i32::MAX)).contains(&n)
}

fn ids_ok(ids: &[i64]) -> bool {
    let mut unique = HashSet::new();
    (1..=200).contains(&ids.len()) && ids.iter().all(|&id| valid_id(id) && unique.insert(id))
}

fn typed<T: DeserializeOwned>(value: Value) -> Result<T> {
    serde_json::from_value(value).map_err(|_| "invalid")
}

fn empty(data: &Value) -> Result<()> {
    if data.as_object().is_some_and(serde_json::Map::is_empty) {
        Ok(())
    } else {
        Err("invalid")
    }
}

fn display(data: &Value, n: usize) -> (String, bool) {
    // This subset has no image operation. Do not leak URL/HTML media markup
    // from the desktop projection. Ordinary math text stays in its own field.
    let input = data.as_str().unwrap_or_default();
    let mut out = String::new();
    let mut remaining = n;
    for line in input.split_inclusive('\n') {
        let lower = line.to_ascii_lowercase();
        let safe = if line.contains("](")
            || line.contains("![")
            || lower.contains("<img")
            || lower.contains("<svg")
            || lower.contains("src=")
            || lower.contains("href=")
            || lower.contains("file:")
            || lower.contains("static/uploads/")
        {
            "〔配图或链接未载入〕\n"
        } else {
            line
        };
        for c in safe.chars().filter(|&c| !c.is_control() || c == '\n') {
            if remaining == 0 {
                return (out, true);
            }
            out.push(c);
            remaining -= 1;
        }
    }
    (out, false)
}

fn projection(row: &Value, full: bool, active: &str) -> Value {
    let (content, truncated) = display(&row["content"], if full { 100_000 } else { 850 });
    let mut result = json!({
        "id":row["id"], "seq_num":row["seq_num"], "version_code":active,
        "has_answer":row["has_answer"].as_bool().unwrap_or(false), "content":content,
        "truncated":truncated, "image_count":0, "knowledge_points":[]
    });
    for field in [
        "question_type",
        "difficulty",
        "category_compulsory",
        "category_chapter",
        "category_knowledge",
        "source",
    ] {
        result[field] = display(&row[field], 500).0.into();
    }
    if full {
        for (field, max) in [
            ("answer_markdown", 120_000),
            ("review", 60_000),
            ("tags", 500),
        ] {
            result[field] = display(&row[field], max).0.into();
        }
        result["edit_revision"] = row["edit_revision"].clone();
        result["images"] = json!([]);
        result["references"] = json!([]);
    }
    result
}

fn row(source: &NativeReader<'_>, id: i64) -> Result<Value> {
    web::get(source.db, id, source.active)
        .map_err(|_| "unavailable")?
        .ok_or("missing")
}

fn valid_questions(source: &NativeReader<'_>, ids: &[i64]) -> Result<()> {
    if !ids_ok(ids) {
        return Err("invalid");
    }
    let mut has = source
        .db
        .prepare_cached("SELECT 1 FROM questions WHERE id=?1")
        .map_err(|_| "unavailable")?;
    for id in ids {
        match has.query_row([id], |_| Ok(())) {
            Ok(()) => {}
            Err(rusqlite::Error::QueryReturnedNoRows) => return Err("missing"),
            Err(_) => return Err("unavailable"),
        }
    }
    Ok(())
}

impl<'a> Session<'a> {
    pub fn new(pairing: &str, source: NativeReader<'a>) -> Result<Self> {
        if !key(pairing) {
            return Err("invalid");
        }
        Ok(Self {
            source,
            pairing: pairing.into(),
            revision: 0,
            draft: None,
            receipts: HashMap::new(),
        })
    }

    /// Input and output follow the private v1 four-byte big-endian frame
    /// convention for library messages. Wrong length/malformed frames produce
    /// no reply. The caller, not this code, authenticates the component.
    pub fn exchange(
        &mut self,
        grant: Option<ApprovedDevice<'_>>,
        bytes: &[u8],
        now: u64,
    ) -> Option<Vec<u8>> {
        let prefix = bytes.get(..4)?.try_into().ok()?;
        let length = u32::from_be_bytes(prefix) as usize;
        if !(2..=MAX_INPUT).contains(&length) || bytes.len() != length + 4 {
            return None;
        }
        let frame: Frame = serde_json::from_slice(&bytes[4..]).ok()?;
        if frame.kind != "library" || frame.seq == 0 {
            return None;
        }
        let outcome = self.handle(grant, frame, now);
        let mut data = serde_json::to_vec(&json!({
            "kind":"reply", "seq":outcome.0, "body":outcome.1
        }))
        .ok()?;
        if data.len() > MAX_REPLY {
            data = serde_json::to_vec(&json!({
                "kind":"reply", "seq":outcome.0, "body":{"error":"size"}
            }))
            .ok()?;
        }
        let mut reply = Vec::with_capacity(data.len() + 4);
        reply.extend_from_slice(&(data.len() as u32).to_be_bytes());
        reply.extend_from_slice(&data);
        Some(reply)
    }

    fn handle(
        &mut self,
        grant: Option<ApprovedDevice<'_>>,
        frame: Frame,
        now: u64,
    ) -> (u64, Value) {
        let result = (|| {
            let verified = grant
                .filter(|g| g.pairing == self.pairing && frame.pairing == self.pairing)
                .ok_or("forbidden")?;
            let scope = Scope::from_wire(&frame.scope)?;
            let scope = scope.min(verified.scope);
            let required = match frame.body.action.as_str() {
                "config" | "search" | "detail" => Scope::Read,
                "basket" | "draft" | "draftSave" | "receipt" => Scope::Paper,
                _ => return Err("forbidden"),
            };
            if scope < required {
                return Err("forbidden");
            }
            let source = self.source;
            self.action(&source, frame.body, now)
        })();
        (
            frame.seq,
            result.unwrap_or_else(|error| json!({"error": error})),
        )
    }

    fn action(&mut self, source: &NativeReader<'_>, body: Body, now: u64) -> Result<Value> {
        let request = match body.action.as_str() {
            "draftSave" | "receipt" => body.request.filter(|s| key(s)).ok_or("invalid")?,
            _ if body.request.is_some() => return Err("invalid"),
            _ => String::new(),
        };
        match body.action.as_str() {
            "config" => {
                empty(&body.data)?;
                Ok(source.config())
            }
            "search" => Self::search(source, typed(body.data)?),
            "detail" => {
                let detail: Detail = typed(body.data)?;
                let id = match (detail.id, detail.sequence) {
                    (Some(id), None) if valid_id(id) => id,
                    (None, Some(sequence)) if valid_id(sequence) => sequence_map(source.db)
                        .map_err(|_| "unavailable")?
                        .into_iter()
                        .find_map(|(id, n)| (n == sequence).then_some(id))
                        .ok_or("missing")?,
                    _ => return Err("invalid"),
                };
                Ok(projection(&row(source, id)?, true, source.active))
            }
            "basket" => {
                let basket: Basket = typed(body.data)?;
                valid_questions(source, &basket.ids)?;
                let mut items = Vec::with_capacity(basket.ids.len());
                for chunk in basket.ids.chunks(30) {
                    let rows = web::paper_rows(source.db, chunk, source.active)
                        .map_err(|_| "unavailable")?;
                    if rows.len() != chunk.len() {
                        return Err("missing");
                    }
                    for (id, item) in chunk.iter().zip(&rows) {
                        if item["id"].as_i64() != Some(*id) {
                            return Err("missing");
                        }
                        items.push(projection(item, false, source.active));
                    }
                }
                Ok(json!({"items": items}))
            }
            "draft" => {
                empty(&body.data)?;
                Ok(self
                    .draft
                    .clone()
                    .unwrap_or_else(|| json!({"revision":0,"questions":[]})))
            }
            "draftSave" => self.stage(source, request, typed(body.data)?, now),
            "receipt" => {
                empty(&body.data)?;
                self.receipts
                    .get(&request)
                    .map(|r| r.staged.clone())
                    .ok_or("noReceipt")
            }
            _ => Err("forbidden"),
        }
    }

    fn search(source: &NativeReader<'_>, input: Search) -> Result<Value> {
        let page = input.page.unwrap_or(1);
        if !(1..=2_000_000).contains(&page)
            || !valid_text(&input.point, 100)
            || [
                &input.q,
                &input.qtype,
                &input.difficulty,
                &input.source,
                &input.compulsory,
                &input.chapter,
                &input.knowledge,
            ]
            .iter()
            .any(|v| !valid_text(v, 350))
            || input.rules.len() > 8
            || input.rules.iter().any(|r| {
                !valid_text(r.keyword.trim(), 64)
                    || !valid_text(&r.field, 64)
                    || !valid_text(&r.operator, 16)
            })
        {
            return Err("invalid");
        }
        let query = Query {
            query: input.q,
            question_type: input.qtype,
            difficulty: input.difficulty,
            source: input.source,
            compulsory: input.compulsory,
            chapter: input.chapter,
            knowledge: input.knowledge,
            knowledge_point_codes: (!input.point.is_empty())
                .then_some(input.point)
                .into_iter()
                .collect(),
            knowledge_point_role: "all".into(),
            active_version_code: source.active.into(),
            search_rules: input.rules,
            page,
            page_size: 12,
            ..Query::default()
        };
        let rows = web::list(source.db, &query, true).map_err(|_| "invalid")?;
        let list = rows["items"].as_array().ok_or("unavailable")?;
        let expanded = if input.expand {
            let ids = list
                .iter()
                .map(|item| item["id"].as_i64().ok_or("unavailable"))
                .collect::<Result<Vec<_>>>()?;
            web::paper_rows(source.db, &ids, source.active)
                .map_err(|_| "unavailable")?
                .into_iter()
                .filter_map(|item| Some((item["id"].as_i64()?, item)))
                .collect::<HashMap<_, _>>()
        } else {
            HashMap::new()
        };
        let mut budget = 256 * 1024;
        let mut items = Vec::with_capacity(list.len());
        for item in list {
            if let Some(detail) = item["id"]
                .as_i64()
                .and_then(|id| expanded.get(&id))
                .filter(|_| budget > 0)
            {
                let detail = projection(detail, true, source.active);
                let size = serde_json::to_vec(&detail)
                    .map_err(|_| "unavailable")?
                    .len();
                if size <= budget.min(64 * 1024) && detail["truncated"] == false {
                    budget -= size;
                    items.push(detail);
                    continue;
                }
            }
            items.push(projection(item, false, source.active));
        }
        let mut result = json!({
            "items":items, "page":rows["page"], "total":rows["total"], "total_pages":rows["total_pages"]
        });
        if input.home {
            result["config"] = source.config();
        }
        Ok(result)
    }

    fn stage(
        &mut self,
        source: &NativeReader<'_>,
        request: String,
        mut draft: Stage,
        now: u64,
    ) -> Result<Value> {
        draft.title = draft.title.trim().into();
        if draft.title.is_empty()
            || !valid_text(&draft.title, 200)
            || !valid_text(&draft.subtitle, 200)
            || !matches!(draft.paper_type.as_str(), "quiz" | "exam" | "exam_19")
            || !(1..=253_402_300_799).contains(&now)
            || draft.questions.iter().any(|q| q.score > 100)
        {
            return Err("invalid");
        }
        if let Some(existing) = self.receipts.get(&request) {
            return if existing.original == draft {
                Ok(existing.staged.clone())
            } else {
                Err("conflict")
            };
        }
        if draft.revision != self.revision {
            return Err("draftConflict");
        }
        if self.receipts.len() >= MAX_RECEIPTS {
            return Err("busy");
        }
        let ids: Vec<_> = draft.questions.iter().map(|q| q.id).collect();
        valid_questions(source, &ids)?;
        let revision = self.revision.checked_add(1).ok_or("busy")?;
        let mut staged = json!(&draft);
        staged["revision"] = revision.into();
        staged["saved"] = now.into();
        staged["show_secret"] = (draft.paper_type != "quiz").into();
        staged["show_notice"] = staged["show_secret"].clone();
        self.receipts.insert(
            request,
            Accepted {
                original: draft,
                staged: staged.clone(),
            },
        );
        self.revision = revision;
        self.draft = Some(staged.clone());
        Ok(staged)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "0123456789abcdef0123456789abcdef";
    const REQUEST: &str = "abcdef0123456789abcdef0123456789";

    fn db() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!("../../storage/src/schema16.sql"))
            .unwrap();
        db.execute(
            "INSERT INTO questions (id,display_order,content,answer_markdown,usage_count)
             VALUES (70,1,?1,'x=2',0),(90,2,'几何题',NULL,6)",
            ["代数题\n![secret](/static/uploads/do-not-send.jpg)"],
        )
        .unwrap();
        db.pragma_update(None, "query_only", true).unwrap();
        db
    }

    fn wire(value: Value) -> Vec<u8> {
        let payload = serde_json::to_vec(&value).unwrap();
        let mut data = (payload.len() as u32).to_be_bytes().to_vec();
        data.extend(payload);
        data
    }

    fn invoke(
        session: &mut Session<'_>,
        grant: Option<Scope>,
        claimed: &str,
        body: Value,
    ) -> Value {
        let bytes = wire(json!({
            "kind":"library", "seq":17, "pairing":ID, "scope":claimed, "body":body
        }));
        let reply = session
            .exchange(
                grant.map(|scope| ApprovedDevice { pairing: ID, scope }),
                &bytes,
                50,
            )
            .unwrap();
        assert_eq!(
            u32::from_be_bytes(reply[..4].try_into().unwrap()) as usize,
            reply.len() - 4
        );
        let value: Value = serde_json::from_slice(&reply[4..]).unwrap();
        assert_eq!(value["kind"], "reply");
        assert_eq!(value["seq"], 17);
        value["body"].clone()
    }

    fn stage(request: &str) -> Value {
        json!({"action":"draftSave","request":request,"data":{
            "title":"小练","paper_type":"quiz","revision":0,
            "questions":[{"id":90,"score":10},{"id":70,"score":0}]
        }})
    }

    #[test]
    fn search_and_id_or_sequence_detail_project_only_phone_data() {
        let db = db();
        let source = NativeReader::new(&db, "A").unwrap();
        let mut session = Session::new(ID, source).unwrap();
        let result = invoke(
            &mut session,
            Some(Scope::Read),
            "read",
            json!({
                "action":"search","data":{"q":"代数","home":true,"expand":true}
            }),
        );
        assert_eq!(result["total"], 1);
        assert_eq!(result["page"], 1);
        assert_eq!(result["config"]["version"], "A");
        assert_eq!(result["items"][0]["id"], 70);
        assert!(!result.to_string().contains("do-not-send"));
        for data in [json!({"id": 70}), json!({"sequence": 1})] {
            let detail = invoke(
                &mut session,
                Some(Scope::Read),
                "read",
                json!({"action":"detail","data":data}),
            );
            assert_eq!(detail["id"], 70);
            assert_eq!(detail["answer_markdown"], "x=2");
            assert_eq!(detail["images"], json!([]));
            assert!(detail.get("image_paths").is_none());
        }
        let wrong = invoke(
            &mut session,
            Some(Scope::Read),
            "read",
            json!({"action":"detail","data":{"id":1}}),
        );
        assert_eq!(wrong["error"], "missing");
    }

    #[test]
    fn absent_or_downgraded_grant_keeps_reads_and_writes_out() {
        let db = db();
        let source = NativeReader::new(&db, "A").unwrap();
        let mut session = Session::new(ID, source).unwrap();
        let request = json!({"action":"search"});
        for grant in [None, Some(Scope::Sample)] {
            assert_eq!(
                invoke(&mut session, grant, "ocr", request.clone())["error"],
                "forbidden"
            );
        }
        assert_eq!(
            invoke(&mut session, Some(Scope::Read), "paper", stage(REQUEST))["error"],
            "forbidden"
        );
        let no_match = wire(json!({
            "kind":"library","seq":17,"pairing":ID,"scope":"read","body":{"action":"config"}
        }));
        let wrong = session
            .exchange(
                Some(ApprovedDevice {
                    pairing: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                    scope: Scope::Read,
                }),
                &no_match,
                50,
            )
            .unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&wrong[4..]).unwrap()["body"]["error"],
            "forbidden"
        );
        assert!(session.draft.is_none());
    }

    #[test]
    fn unknown_actions_and_non_contract_fields_are_not_executed() {
        let db = db();
        let source = NativeReader::new(&db, "A").unwrap();
        let mut session = Session::new(ID, source).unwrap();
        for action in [
            "image",
            "ocr",
            "write",
            "delete",
            "grant",
            "export",
            "/api/questions",
        ] {
            assert_eq!(
                invoke(
                    &mut session,
                    Some(Scope::Paper),
                    "ocr",
                    json!({"action":action})
                )["error"],
                "forbidden"
            );
        }
        assert_eq!(
            invoke(
                &mut session,
                Some(Scope::Read),
                "read",
                json!({"action":"search","data":{"path":"private.db"}})
            )["error"],
            "invalid"
        );
        assert_eq!(
            invoke(
                &mut session,
                Some(Scope::Read),
                "read",
                json!({"action":"detail","data":{"id":70,"sequence":1}})
            )["error"],
            "invalid"
        );
    }

    #[test]
    fn staged_selection_preserves_order_and_zero_without_saving_a_paper() {
        let db = db();
        let source = NativeReader::new(&db, "A").unwrap();
        let mut session = Session::new(ID, source).unwrap();
        let initial = stage(REQUEST);
        let staged = invoke(&mut session, Some(Scope::Paper), "paper", initial.clone());
        assert_eq!(staged["questions"], initial["data"]["questions"]);
        assert_eq!(staged["revision"], 1);
        assert_eq!(staged["saved"], 50);
        assert_eq!(
            invoke(&mut session, Some(Scope::Paper), "paper", initial.clone()),
            staged
        );
        assert_eq!(
            invoke(
                &mut session,
                Some(Scope::Paper),
                "paper",
                json!({"action":"receipt","request":REQUEST})
            ),
            staged
        );
        assert_eq!(
            invoke(
                &mut session,
                Some(Scope::Paper),
                "paper",
                json!({"action":"draft"})
            ),
            staged
        );
        let mut conflict = initial;
        conflict["data"]["questions"][0]["score"] = 11.into();
        assert_eq!(
            invoke(&mut session, Some(Scope::Paper), "paper", conflict)["error"],
            "conflict"
        );
        let stale = stage("ffffffffffffffffffffffffffffffff");
        assert_eq!(
            invoke(&mut session, Some(Scope::Paper), "paper", stale)["error"],
            "draftConflict"
        );
        assert_eq!(
            db.query_row("SELECT count(*) FROM papers", [], |r| r.get::<_, u32>(0))
                .unwrap(),
            0
        );
        assert_eq!(
            db.query_row("SELECT sum(usage_count) FROM questions", [], |r| r
                .get::<_, u32>(0))
                .unwrap(),
            6
        );
    }

    #[test]
    fn missing_or_duplicate_questions_reject_the_entire_selection() {
        let db = db();
        let source = NativeReader::new(&db, "A").unwrap();
        let mut session = Session::new(ID, source).unwrap();
        let mut request = stage(REQUEST);
        request["data"]["questions"][1]["id"] = 404.into();
        assert_eq!(
            invoke(&mut session, Some(Scope::Paper), "paper", request.clone())["error"],
            "missing"
        );
        request["data"]["questions"][1]["id"] = 90.into();
        assert_eq!(
            invoke(&mut session, Some(Scope::Paper), "paper", request)["error"],
            "invalid"
        );
        assert!(session.draft.is_none());
        assert_eq!(
            invoke(
                &mut session,
                Some(Scope::Paper),
                "paper",
                json!({"action":"receipt","request":REQUEST})
            )["error"],
            "noReceipt"
        );
    }

    #[test]
    fn rejects_oversize_truncated_zero_sequence_and_non_library_frames() {
        let db = db();
        let source = NativeReader::new(&db, "A").unwrap();
        let mut session = Session::new(ID, source).unwrap();
        let mut valid = json!({
            "kind":"library","seq":1,"pairing":ID,"scope":"read","body":{"action":"config"}
        });
        let first = wire(valid.clone());
        assert!(session
            .exchange(None, &first[..first.len() - 1], 50)
            .is_none());
        assert!(session
            .exchange(None, &((MAX_INPUT + 1) as u32).to_be_bytes(), 50)
            .is_none());
        valid["seq"] = 0.into();
        assert!(session.exchange(None, &wire(valid.clone()), 50).is_none());
        valid["seq"] = 9.into();
        valid["kind"] = "admin".into();
        assert!(session.exchange(None, &wire(valid), 50).is_none());
    }
}
