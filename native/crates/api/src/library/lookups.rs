//! Editor directories share the same SQLite read snapshot as the question list.
use super::*;
use std::collections::BTreeSet;

fn query(url: &str) -> Value {
    let mut q = json!({});
    for (k, v) in form_urlencoded::parse(url.split_once('?').map_or("", |x| x.1).as_bytes()) {
        q[k.as_ref()] = v.as_ref().into();
    }
    q
}

pub(super) fn points(c: &Connection, url: &str, active: &str) -> Result<Value> {
    let q = query(url);
    let version = q["version_code"]
        .as_str()
        .filter(|x| !x.trim().is_empty())
        .unwrap_or(active)
        .trim()
        .to_ascii_uppercase();
    if !matches!(version.as_str(), "A" | "B" | "S" | "N" | "X" | "H") {
        return Err(invalid());
    }
    let limit = q.get("limit").map(integer).transpose()?.unwrap_or(700);
    let offset = q.get("offset").map(integer).transpose()?.unwrap_or(0);
    let catalog = knowledge::catalog()?;
    let hierarchy = &catalog["hierarchies"][&version];
    let mut result = mathbank_search::catalog::directory(
        c,
        text(&q, "q"),
        &version,
        text(&q, "compulsory"),
        text(&q, "chapter"),
        text(&q, "knowledge"),
        limit.try_into().map_err(|_| invalid())?,
        offset.try_into().map_err(|_| invalid())?,
        Some(hierarchy),
    )
    .map_err(|_| invalid())?;
    let mut aliases: HashMap<&str, Vec<&str>> = HashMap::new();
    for (from, to) in catalog["source_code_aliases"]
        .as_object()
        .into_iter()
        .flatten()
    {
        if let Some(code) = to.as_str() {
            aliases.entry(code).or_default().push(from)
        }
    }
    for point in result["items"].as_array_mut().ok_or_else(invalid)? {
        let code = text(point, "code");
        let mut codes = vec![];
        if matches!(text(point, "source"), "zhixue" | "zxxk") {
            codes.push(code)
        }
        if let Some(list) = aliases.get(code) {
            codes.extend(list)
        }
        point["source_codes"] = json!(codes);
    }
    if let Some(o) = result.as_object_mut() {
        o.remove("next_offset");
        o.remove("truncated");
    }
    if offset == 0 {
        result["hierarchy"] = if hierarchy.is_array() {
            hierarchy.clone()
        } else {
            json!([])
        }
    }
    Ok(result)
}

pub(super) fn categories(c: &Connection, meta: &Value) -> Result<Value> {
    let mut out = meta["curriculum"].clone();
    if !out.is_object() {
        return Err(invalid());
    }
    let mut stmt = c.prepare(
        "SELECT DISTINCT category_compulsory,category_chapter,category_knowledge FROM questions
        WHERE coalesce(category_compulsory,'')<>''",
    )?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let comp: String = row.get(0)?;
        let chap: Option<String> = row.get(1)?;
        let label: Option<String> = row.get(2)?;
        if out.get(&comp).is_none() {
            out[&comp] = json!({})
        }
        let Some(chap) = chap.filter(|s| !s.is_empty()) else {
            continue;
        };
        let sections = out[&comp]
            .as_object_mut()
            .ok_or_else(invalid)?
            .entry(chap)
            .or_insert(json!([]));
        let sections = sections.as_array_mut().ok_or_else(invalid)?;
        if let Some(s) = label.filter(|s| !s.is_empty()) {
            if !sections.iter().any(|item| item == &s) {
                sections.push(s.into())
            }
        }
    }
    Ok(out)
}

pub(super) fn sub_knowledge(c: &Connection, meta: &Value, url: &str) -> Result<Value> {
    let q = query(url);
    let version = text(meta, "curriculum_version");
    let mut stmt = c.prepare(
        "SELECT DISTINCT s.compulsory,s.chapter,s.knowledge FROM question_sub_knowledge s
        JOIN question_curriculums qc ON qc.id=s.curriculum_id WHERE qc.version_code=?",
    )?;
    let existing = stmt
        .query_map([version], |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?]))?
        .collect::<rusqlite::Result<BTreeSet<[String; 3]>>>()?;
    let mut all = existing.clone();
    for (comp, chapters) in meta["curriculum"].as_object().into_iter().flatten() {
        for (chap, leaves) in chapters.as_object().into_iter().flatten() {
            for name in leaves
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter(|s| !s.trim().is_empty())
            {
                all.insert([comp.clone(), chap.clone(), name.to_owned()]);
            }
        }
    }
    let select = |paths: BTreeSet<[String; 3]>| {
        paths
            .into_iter()
            .filter(|path| {
                ["compulsory", "chapter", "knowledge"]
                    .iter()
                    .zip(path)
                    .all(|(k, s)| text(&q, k).is_empty() || text(&q, k) == s)
            })
            .map(|[a, b, c]| json!({"compulsory":a,"chapter":b,"knowledge":c}))
            .collect::<Vec<_>>()
    };
    Ok(
        json!({"version_code":version,"sub_knowledge":select(all),"existing_sub_knowledge":select(existing)}),
    )
}

pub(super) fn sources(c: &Connection) -> Result<Value> {
    let mut stmt = c.prepare("SELECT DISTINCT source FROM questions WHERE source IS NOT NULL")?;
    let mut items = stmt
        .query_map([], |r| Ok(r.get::<_, String>(0)?.trim().to_owned()))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    items.retain(|v| !v.is_empty());
    items.sort_by_cached_key(|s| s.to_lowercase());
    Ok(json!(items))
}

pub(super) fn associated(c: &Connection, url: &str) -> Result<Value> {
    let q = query(url);
    let number = |name: &str| -> Result<Option<i64>> {
        q.get(name)
            .map(|v| {
                integer(v)
                    .ok()
                    .filter(|i| *i > 0)
                    .ok_or_else(|| error(422, "参数必须是正整数"))
            })
            .transpose()
    };
    let limit = number("page_size")?.unwrap_or(20).min(20);
    let target = number("question_id")?;
    let seq = number("seq_num")?;
    let exclude = number("exclude_id")?;
    let requested = number("page")?.unwrap_or(1);
    let (phrase, bindings) = mathbank_search::reader::literal_phrase(
        c,
        text(&q, "q"),
        mathbank_search::reader::PhraseScope::Association,
    )?;
    let mut values = vec![target.into(), exclude.into(), seq.into()];
    values.extend(bindings);
    values.push((requested - 1).into());
    let custom = c.query_row(
        "SELECT EXISTS(SELECT 1 FROM questions WHERE display_order IS NOT NULL)",
        [],
        |r| r.get::<_, bool>(0),
    )?;
    let sort = if custom {
        "coalesce(q.display_order,q.id)"
    } else {
        "q.created_at"
    };
    // Resolve the global sequence before filters. Evaluate image masking once
    // for the count and the clamped page, then fetch only the selected labels.
    let mut stmt = c.prepare(&format!(
        "WITH hits AS MATERIALIZED (
            SELECT q.id, row_number() OVER(ORDER BY {sort} DESC,q.id DESC) AS pos
            FROM questions q WHERE (?1 IS NULL OR q.id=?1) AND (?2 IS NULL OR q.id<>?2)
            AND (?3 IS NULL OR q.id=(SELECT id FROM questions ORDER BY coalesce(display_order,id),id LIMIT 1 OFFSET ?3-1))
            AND {phrase}
        ), bounds AS (
            SELECT count(*) AS total, min(?,max(0,(count(*)-1)/{limit}))*{limit} AS start FROM hits
        )
        SELECT total,q.id,q.question_type,substr(q.content,1,2048)
        FROM bounds LEFT JOIN hits ON pos>start AND pos<=start+{limit}
        LEFT JOIN questions q ON q.id=hits.id ORDER BY pos"
    ))?;
    let mut rows = stmt.query(rusqlite::params_from_iter(values))?;
    let mut total = 0i64;
    let mut ids = Vec::new();
    let mut items = Vec::new();
    while let Some(row) = rows.next()? {
        total = row.get(0)?;
        let Some(id) = row.get::<_, Option<i64>>(1)? else {
            continue;
        };
        let stem = row.get::<_, String>(3)?;
        let mut content = mathbank_search::strip_attribution(&stem)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if content.chars().count() > 180 {
            content = content.chars().take(179).chain(['…']).collect();
        }
        ids.push(id);
        items.push(
            json!({"id":id,"question_type":row.get::<_,Option<String>>(2)?,"content":content}),
        );
    }
    let ranks = mathbank_search::details::sequences_for(c, &ids, false)?;
    for (item, id) in items.iter_mut().zip(ids) {
        item["seq_num"] = ranks.get(&id).ok_or_else(invalid).copied()?.into();
    }
    let pages = ((total + limit - 1) / limit).max(1);
    let page = requested.min(pages);
    Ok(json!({"items":items,"page":page,"total":total,"page_size":limit,"total_pages":pages}))
}
