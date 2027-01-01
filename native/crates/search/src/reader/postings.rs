//! Disposable literal-search postings. SQL on the caller's original snapshot
//! always decides filters, visibility, order, page boundaries and counts.
use super::{
    browser_whitespace, invalid, parse_sequence, Query, MAX_SEARCH_RULES, MAX_WEB_KEYWORD_BYTES,
    SEARCH_FIELDS,
};
use rusqlite::{params, Connection, OpenFlags, Result};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const BATCH: usize = 128;
const MAX_TEXT: usize = 128 * 1024;
const CANDIDATES: usize = 16_384;
const DIVIDER: char = '\x01';
type Stamp = (u64, i64);

// A divider between characters makes every literal pair a trigram. MATCH
// receives quoted, bounded tokens even for quotes, TeX and FTS operators.
pub(super) fn pair_expression(q: &Query, agent: bool) -> Option<String> {
    let term = q.query.trim_matches(browser_whitespace);
    if parse_sequence(term).is_some() || term.len() > MAX_WEB_KEYWORD_BYTES {
        return None;
    }
    let mut pairs = Vec::new();
    for word in term
        .split(browser_whitespace)
        .filter(|s| !s.is_empty())
        .take(MAX_SEARCH_RULES)
        .chain(
            q.search_rules
                .iter()
                .take(MAX_SEARCH_RULES)
                .filter(|rule| !agent && rule.operator == "include")
                .map(|r| r.keyword.trim()),
        )
    {
        if word.contains(['\0', DIVIDER]) {
            continue;
        }
        for (a, b) in word.chars().zip(word.chars().skip(1)).take(8) {
            let token = format!("{a}{DIVIDER}{b}").replace('"', "\"\"");
            let literal = format!("\"{token}\"");
            if !pairs.contains(&literal) {
                pairs.push(literal);
                if pairs.len() == 24 {
                    return Some(pairs.join(" AND "));
                }
            }
        }
    }
    (!pairs.is_empty()).then(|| pairs.join(" AND "))
}

fn empty_index() -> Result<Connection> {
    // SQLite owns the unnamed temporary database and removes it on close.
    // No question text, index or stamp is written to the library.
    let db = Connection::open("")?;
    db.execute_batch(
        "PRAGMA cache_size=-8192;
         PRAGMA max_page_count=262144;
         CREATE VIRTUAL TABLE candidates USING fts5(body,content='',contentless_delete=1,
            detail=none,tokenize='trigram');
         CREATE TABLE stamps(id INTEGER PRIMARY KEY,digest BLOB);
         CREATE INDEX unchecked_rows ON stamps(id) WHERE digest IS NULL;",
    )?;
    Ok(db)
}

fn replace_batch(
    index: &mut Connection,
    last: Option<i64>,
    rows: &[(i64, Option<String>)],
    stop: &AtomicBool,
) -> Result<usize> {
    // Include gaps and the empty final batch so deleted IDs cannot survive.
    let end = rows.last().map(|r| r.0);
    let tx = index.transaction()?;
    let mut old = {
        let mut query = tx.prepare_cached("SELECT id,digest FROM stamps WHERE id>=? AND id<=?")?;
        let entries = query.query_map(
            params![
                last.map_or(i64::MIN, |v| v.saturating_add(1)),
                end.unwrap_or(i64::MAX)
            ],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<Vec<u8>>>(1)?)),
        )?;
        entries.collect::<Result<HashMap<_, _>>>()?
    };
    let mut changed = 0;
    {
        let mut remove = tx.prepare_cached("DELETE FROM candidates WHERE rowid=?")?;
        let mut insert = tx.prepare_cached("INSERT INTO candidates(rowid,body) VALUES(?,?)")?;
        let mut stamp = tx.prepare_cached("INSERT OR REPLACE INTO stamps VALUES(?,?)")?;
        for (id, text) in rows {
            if stop.load(Ordering::Relaxed) {
                return Err(invalid("index stopped"));
            }
            let digest = text.as_ref().map(|s| Sha256::digest(s.as_bytes()).to_vec());
            if let Some(prior) = old.remove(id) {
                if prior == digest {
                    continue;
                }
                if prior.is_some() {
                    remove.execute([id])?;
                }
            }
            if let Some(text) = text {
                let mut paired = String::with_capacity(text.len() * 2);
                for c in text.chars() {
                    paired.push(c);
                    paired.push(DIVIDER);
                }
                paired.pop();
                insert.execute(params![id, paired])?;
            }
            stamp.execute(params![id, digest])?;
            changed += 1;
        }
        let mut forget = tx.prepare_cached("DELETE FROM stamps WHERE id=?")?;
        for (id, digest) in old {
            if digest.is_some() {
                remove.execute([id])?;
            }
            forget.execute([id])?;
            changed += 1;
        }
    }
    tx.commit()?;
    Ok(changed)
}

fn refresh(source: &Connection, index: &mut Connection, stop: &AtomicBool) -> Result<usize> {
    let projection = SEARCH_FIELDS
        .iter()
        .map(|f| format!("coalesce({f},'')"))
        .collect::<Vec<_>>()
        .join(" || char(10) || ");
    // The cutoff is only a performance limit. Large/binary rows are always
    // submitted to the original SQL, even if no indexed term matches them.
    let projection =
        format!("CASE WHEN length(CAST(({projection}) AS BLOB))<={MAX_TEXT} THEN {projection} END");
    let mut last = None;
    let mut changed = 0;
    loop {
        if stop.load(Ordering::Relaxed) {
            return Err(invalid("index stopped"));
        }
        let rows = {
            let mut read =
                source
                    .prepare_cached(&format!(
                "SELECT id,{projection} FROM questions WHERE id>=? ORDER BY id LIMIT {BATCH}"))?;
            let batch =
                read.query_map([last.map_or(i64::MIN, |v: i64| v.saturating_add(1))], |r| {
                    let text = r.get::<_, Option<String>>(1)?.filter(|s| !s.contains('\0'));
                    Ok((r.get::<_, i64>(0)?, text))
                })?;
            batch.collect::<Result<Vec<_>>>()?
        };
        changed += replace_batch(index, last, &rows, stop)?;
        last = rows.last().map(|r| r.0);
        if last.is_none() || last == Some(i64::MAX) {
            break;
        }
        // No statement is active on the bank while building postings.
        thread::yield_now();
    }
    Ok(changed)
}

pub(super) fn build_pairs(conn: &Connection) -> Result<Connection> {
    let mut index = empty_index()?;
    refresh(conn, &mut index, &AtomicBool::new(false))?;
    Ok(index)
}

pub(super) fn candidate_ids(index: &Connection, expression: String) -> Result<Option<String>> {
    let mut find = index.prepare(
        "SELECT rowid FROM candidates WHERE candidates MATCH ?1
         UNION ALL SELECT id FROM stamps WHERE digest IS NULL LIMIT ?2",
    )?;
    let ids = find
        .query_map(params![expression, CANDIDATES as i64 + 1], |r| {
            r.get::<_, i64>(0)
        })?
        .collect::<Result<Vec<_>>>()?;
    if ids.len() > CANDIDATES {
        return Ok(None);
    }
    Ok(Some(
        serde_json::to_string(&ids).map_err(|_| invalid("candidate ids"))?,
    ))
}

// The stamp belongs to one Writer. Library samples it on the same connection
// both before and after pinning its read transaction. An intervening write,
// including an external commit, makes all older worker results ineligible.
struct Worker {
    stamp: Stamp,
    stop: Arc<AtomicBool>,
    handle: JoinHandle<Result<Connection>>,
}

#[derive(Default)]
pub struct SearchCache {
    ready: Option<Stamp>,
    index: Option<Connection>,
    worker: Option<Worker>,
    retry_at: Option<Instant>,
    path: Option<PathBuf>,
}

impl Drop for SearchCache {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            worker.stop.store(true, Ordering::Release);
            let _ = worker.handle.join();
        }
    }
}

impl SearchCache {
    fn collect(&mut self) {
        if self.worker.as_ref().is_some_and(|w| w.handle.is_finished()) {
            let worker = self.worker.take().unwrap();
            match worker.handle.join() {
                Ok(Ok(index)) => {
                    self.ready = Some(worker.stamp);
                    self.index = Some(index);
                }
                _ => self.retry_at = Some(Instant::now() + Duration::from_secs(60)),
            }
        }
    }

    pub(crate) fn candidates(&mut self, c: &Connection, stamp: Stamp, q: &Query) -> Option<String> {
        let expression = pair_expression(q, false)?;
        self.collect();
        if self.worker.is_some() || self.retry_at.is_some_and(|delay| Instant::now() < delay) {
            return None;
        }
        let path = std::path::Path::new(c.path()?);
        if !path.is_absolute() || self.path.as_deref().is_some_and(|p| p != path) {
            return None;
        }
        if self.ready == Some(stamp) {
            return candidate_ids(self.index.as_ref()?, expression)
                .ok()
                .flatten();
        }
        self.ready = None;
        let path = path.to_owned();
        self.path = Some(path.clone());
        let prior = self.index.take();
        let stop = Arc::new(AtomicBool::new(false));
        let request = Arc::clone(&stop);
        let spawn = thread::Builder::new()
            .name("mathbank-search".into())
            .spawn(move || {
                let db = Connection::open_with_flags(
                    path,
                    OpenFlags::SQLITE_OPEN_READ_ONLY
                        | OpenFlags::SQLITE_OPEN_NO_MUTEX
                        | OpenFlags::SQLITE_OPEN_NOFOLLOW,
                )?;
                db.busy_timeout(Duration::from_millis(50))?;
                db.pragma_update(None, "query_only", true)?;
                let mut index = match prior {
                    Some(db) => db,
                    None => empty_index()?,
                };
                refresh(&db, &mut index, &request)?;
                Ok(index)
            });
        match spawn {
            Ok(handle) => {
                self.worker = Some(Worker {
                    stamp,
                    stop,
                    handle,
                })
            }
            Err(_) => self.retry_at = Some(Instant::now() + Duration::from_secs(60)),
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reader::{filtered_list, list, SearchRule};
    use mathbank_storage::{readonly::ReadOnlyDatabase, schema::DDL, writer::Writer};

    fn wait(cache: &mut SearchCache) {
        let deadline = Instant::now() + Duration::from_secs(15);
        while cache.worker.is_some() {
            cache.collect();
            assert!(Instant::now() < deadline, "index did not finish");
            thread::sleep(Duration::from_millis(2));
        }
        assert!(cache.ready.is_some(), "index worker failed");
    }

    #[test]
    fn first_search_and_writes_fall_back_until_matching_postings_are_ready() {
        let lab = tempfile::tempdir().unwrap();
        let project = mathbank_storage::native_library::create(&lab.path().join("bank")).unwrap();
        let db = Writer::open_native(&project).unwrap();
        let external = Connection::open(project.database()).unwrap();
        external.execute_batch(r"WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM seq WHERE n<290)
            INSERT INTO questions(id,content) SELECT n,'普通题目' FROM seq;
            UPDATE questions SET content='二次函数 $\frac{1}{2}$', review='分式', source='合成样例' WHERE id=5;
            UPDATE questions SET content='![图](/static/uploads/函数.png)' WHERE id=6;
            UPDATE questions SET content='低温度',tags='百分%_号' WHERE id=7;").unwrap();
        external
            .execute(
                "UPDATE questions SET content=? WHERE id=8",
                ["函数".repeat(MAX_TEXT / 4)],
            )
            .unwrap();
        external
            .execute("UPDATE questions SET tags=? WHERE id=10", ["其他\0说明"])
            .unwrap();
        let mut cache = SearchCache::default();
        let pin = || {
            let before = db.change_stamp().unwrap();
            let bank = ReadOnlyDatabase::open(project.database()).unwrap();
            assert_eq!(db.change_stamp(), Some(before));
            (bank, before)
        };
        let (bank, stamp) = pin();
        let c = bank.connection();
        let query = |s: &str| Query {
            query: s.into(),
            page_size: 1,
            ..Default::default()
        };
        assert!(cache.candidates(c, stamp, &query("#5")).is_none());
        assert!(cache.candidates(c, stamp, &query("题")).is_none());
        assert!(cache.worker.is_none());
        let q = query("函数");
        assert!(cache.candidates(c, stamp, &q).is_none());
        assert_eq!(list(c, &q).unwrap().total, 2);
        wait(&mut cache);
        for term in [
            "函数",
            r"\frac",
            "函数 分式 合成",
            "函数 普通",
            "#5",
            "5",
            "%_",
            "A\"B",
            "温度",
            "普通题目",
        ] {
            for page in [1, 2, 900] {
                let q = Query {
                    page,
                    ..query(term)
                };
                let ids = cache.candidates(c, stamp, &q);
                if !matches!(term, "#5" | "5") {
                    assert!(ids.is_some(), "{term}");
                }
                assert_eq!(
                    filtered_list(c, &q, ids).unwrap(),
                    list(c, &q).unwrap(),
                    "{term} page {page}"
                );
            }
        }
        let rule = Query {
            search_rules: vec![
                SearchRule {
                    field: "review".into(),
                    operator: "include".into(),
                    keyword: "分式".into(),
                },
                SearchRule {
                    field: "tags".into(),
                    operator: "exclude".into(),
                    keyword: "其他".into(),
                },
            ],
            ..Default::default()
        };
        let ids = cache.candidates(c, stamp, &rule);
        assert!(ids.is_some());
        assert_eq!(
            filtered_list(c, &rule, ids).unwrap(),
            list(c, &rule).unwrap()
        );
        db.write::<_, mathbank_storage::writer::Failure>(|tx| {
            assert!(db.change_stamp().is_none());
            tx.execute("UPDATE questions SET content='新函数' WHERE id=1", [])?;
            Ok(())
        })
        .unwrap();
        let (bank2, second) = pin();
        assert_ne!(stamp, second);
        assert!(cache.candidates(bank2.connection(), second, &q).is_none());
        // A commit while refreshing must not make the first worker authoritative.
        external
            .execute_batch(
                "DELETE FROM questions WHERE id IN (5,8,10,290);
            UPDATE questions SET content='第三个函数' WHERE id=12;",
            )
            .unwrap();
        let (bank3, third) = pin();
        assert_ne!(second, third);
        wait(&mut cache);
        let c3 = bank3.connection();
        assert!(cache.candidates(c3, third, &q).is_none());
        wait(&mut cache);
        let ids = cache.candidates(c3, third, &q).unwrap();
        assert_eq!(ids, "[1,6,12]");
        assert_eq!(
            filtered_list(c3, &q, Some(ids)).unwrap(),
            list(c3, &q).unwrap()
        );
        assert_eq!(list(c, &q).unwrap().total, 2);
        assert_eq!(list(bank2.connection(), &q).unwrap().total, 3);
        assert_eq!(list(c3, &q).unwrap().total, 2);
        assert!(cache.candidates(c, stamp, &q).is_none());
    }

    #[test]
    fn refresh_reuses_unchanged_rows_and_caps_common_terms() {
        let source = Connection::open_in_memory().unwrap();
        source.execute_batch(DDL).unwrap();
        source
            .execute_batch(
                "WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM seq WHERE n<=16384)
            INSERT INTO questions(id,content) SELECT n,'公共' FROM seq;",
            )
            .unwrap();
        let mut index = empty_index().unwrap();
        let stop = AtomicBool::new(false);
        assert_eq!(refresh(&source, &mut index, &stop).unwrap(), CANDIDATES + 1);
        let q = Query {
            query: "公共".into(),
            ..Default::default()
        };
        assert_eq!(
            candidate_ids(&index, pair_expression(&q, false).unwrap()).unwrap(),
            None
        );
        source
            .execute_batch(
                "UPDATE questions SET usage_count=1;
            UPDATE questions SET tags='关键字' WHERE id=1;
            DELETE FROM questions WHERE id IN (9,16385);",
            )
            .unwrap();
        assert_eq!(refresh(&source, &mut index, &stop).unwrap(), 3);
        assert_eq!(refresh(&source, &mut index, &stop).unwrap(), 0);
        let q = Query {
            query: "关键".into(),
            ..Default::default()
        };
        assert_eq!(
            candidate_ids(&index, pair_expression(&q, false).unwrap())
                .unwrap()
                .as_deref(),
            Some("[1]")
        );
    }
}
