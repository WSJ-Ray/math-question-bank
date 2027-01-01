//! Local variant recommendations. Labels and their evidence patterns are adapted
//! from JudgePeach/MathBank V4.0.0 (AGPL-3.0). Never submit material to a model.
use super::*;
use crate::library::{error, missing};
use rusqlite::OptionalExtension;
use serde::Deserialize;

const MAX_CANDIDATES: usize = 120;
const MAX_RESULTS: usize = 12;

type Rules = Vec<(String, String, Regex)>;
type Clues = BTreeMap<String, (String, Value)>;

fn rules() -> &'static Rules {
    static TABLE: OnceLock<Rules> = OnceLock::new();
    TABLE.get_or_init(|| {
        let rows: Vec<[String; 3]> = serde_json::from_str(include_str!("variant_rules.json"))
            .expect("checked-in variant rules");
        rows.into_iter()
            .map(|[kind, label, pat]| (kind, label, Regex::new(&pat).expect("variant rule")))
            .collect()
    })
}

fn clues(answer: &str, review: &str) -> Clues {
    static SKIP: OnceLock<Regex> = OnceLock::new();
    let skip = SKIP.get_or_init(|| {
        Regex::new(
            r"(?s)<!--.*?(?:-->|$)|```.*?(?:```|$)|`[^`\n]*(?:`|$)|<[^>\n]*>|!\[[^\]]*\]\([^)]*\)",
        )
        .unwrap()
    });
    let mut found = BTreeMap::new();
    for (field, raw) in [("answer_markdown", answer), ("review", review)] {
        let raw: String = raw.chars().take(6000).collect();
        let clean = skip.replace_all(&raw, "\n");
        for line in clean.split(['。', '；', '！', '？', '\n']).map(str::trim) {
            if line.is_empty() || line.chars().count() > 200 || !raw.contains(line) {
                continue;
            }
            for (kind, label, pattern) in rules() {
                if found.contains_key(label) {
                    continue;
                }
                let warn = [
                    "注意",
                    "易错",
                    "遗漏",
                    "易漏",
                    "勿忘",
                    "警惕",
                    "忽略",
                    "忽视",
                    "切勿",
                    "误区",
                    "漏掉",
                    "错因",
                    "误以为",
                    "忘记",
                    "易误",
                    "漏解",
                    "误将",
                ];
                for m in pattern.find_iter(line) {
                    let prior = line[..m.start()]
                        .rsplit(['，', ',', '：', ';'])
                        .next()
                        .unwrap_or("");
                    if [
                        "不必",
                        "不宜",
                        "不应",
                        "不能",
                        "不可",
                        "不用",
                        "不需要",
                        "无需",
                        "无须",
                        "未用",
                        "没用",
                        "不是",
                        "并非",
                        "误用",
                        "错用",
                        "避免",
                        "若用",
                        "不涉及",
                        "不适合",
                        "假如",
                    ]
                    .iter()
                    .any(|v| prior.contains(v))
                    {
                        continue;
                    }
                    if kind == "method" && warn.iter().any(|v| line[..m.start()].contains(v)) {
                        continue;
                    }
                    if kind == "pitfall"
                        && (!warn.iter().any(|v| line.contains(v))
                            || (label == "空集情形" && prior.ends_with('非'))
                            || (label == "公比为 1"
                                && line[m.end()..]
                                    .chars()
                                    .next()
                                    .is_some_and(|v| v.is_ascii_digit())))
                    {
                        continue;
                    }
                    found.insert(
                        label.clone(),
                        (
                            kind.clone(),
                            json!({"field":field,"quote":line,"term":m.as_str()}),
                        ),
                    );
                    break;
                }
            }
        }
    }
    found
}

#[derive(Default)]
struct ProblemText {
    group: String,
    answer: String,
    review: String,
    chapter: String,
    topic: String,
    stem: String,
}
fn material(c: &Connection, id: i64) -> Result<Option<ProblemText>> {
    Ok(c.query_row("SELECT coalesce(association_group_id,''),substr(coalesce(answer_markdown,''),1,6000),substr(coalesce(review,''),1,6000),coalesce(category_chapter,''),coalesce(category_knowledge,''),substr(coalesce(content,''),1,6000) FROM questions WHERE id=?", [id],
       |r| Ok(ProblemText {group:r.get(0)?,answer:r.get(1)?,review:r.get(2)?,chapter:r.get(3)?,topic:r.get(4)?,stem:r.get(5)?})).optional()?)
}
fn same_shape(a: &str, b: &str) -> bool {
    static TOKENS: OnceLock<Regex> = OnceLock::new();
    let tokens =
        TOKENS.get_or_init(|| Regex::new(r"\\[A-Za-z]+|[0-9]+(?:\.[0-9]+)?|[^\s]").unwrap());
    let shape = |s: &str| {
        let mut out = Vec::new();
        let mut power = false;
        for m in tokens.find_iter(mathbank_search::strip_attribution(s)) {
            let token = m.as_str();
            out.push(if !power && token.as_bytes()[0].is_ascii_digit() {
                "#".into()
            } else {
                token.to_owned()
            });
            if token != "{" {
                power = token == "^";
            }
        }
        out
    };
    if a == b || a.contains('#') || b.contains('#') || a.len() > 12000 || b.len() > 12000 {
        return false;
    }
    let a = shape(a);
    let math = a
        .iter()
        .any(|t| t.starts_with('\\') || ["+", "-", "=", "^", "<", ">", "/"].contains(&t.as_str()));
    math && a.len() >= 8 && a == shape(b)
}
// Use the existing indexed neighborhoods before textual scoring. Never do an
// ORDER BY full-answer scan across the whole bank to find twelve suggestions.
fn neighborhood(c: &Connection, qid: i64, seed: &ProblemText) -> Result<BTreeSet<i64>> {
    let mut candidates = BTreeSet::new();
    let mut read = |sql: &str, params: Vec<Sql>| -> Result<()> {
        let mut st = c.prepare(sql)?;
        for id in st.query_map(params_from_iter(params), |r| r.get::<_, i64>(0))? {
            candidates.insert(id?);
        }
        Ok(())
    };
    for (column, value, limit) in [
        ("association_group_id", &seed.group, 24),
        ("category_knowledge", &seed.topic, 480),
        ("category_chapter", &seed.chapter, 240),
    ] {
        if !value.trim().is_empty() {
            read(
                &format!(
                    "SELECT id FROM questions WHERE {column}=? ORDER BY id DESC LIMIT {limit}"
                ),
                vec![Sql::Text(value.clone())],
            )?;
        }
    }
    read("SELECT DISTINCT p.question_id FROM question_knowledge_points p WHERE p.point_code IN (SELECT s.point_code FROM question_knowledge_points s WHERE s.question_id=? LIMIT 24) LIMIT 480",vec![Sql::Integer(qid)])?;
    for (sign, order) in [("<", "DESC"), (">", "ASC")] {
        read(
            &format!("SELECT id FROM questions WHERE id {sign} ? ORDER BY id {order} LIMIT 120"),
            vec![Sql::Integer(qid)],
        )?;
    }
    for prefix in ["", "text_"] {
        for band in 0..8 {
            let col = format!("{prefix}band{band}");
            let narrow = if prefix.is_empty() {
                String::new()
            } else {
                format!(" AND seed.{col} NOT IN ('','ffffffffffffffff')")
            };
            read(&format!("SELECT hit.question_id FROM question_fingerprints seed JOIN question_fingerprints hit ON hit.fingerprint_version=seed.fingerprint_version AND hit.{col}=seed.{col} WHERE seed.question_id=? AND seed.fingerprint_version=? AND seed.status='ready' AND hit.status='ready' {narrow} LIMIT 65"),vec![Sql::Integer(qid),Sql::Integer(mathbank_search::FINGERPRINT_VERSION.into())])?;
        }
    }
    Ok(candidates)
}
fn revision(row: &Value) -> String {
    let mut row = row.clone();
    if let Some(fields) = row.as_object_mut() {
        // Display numbers and usage can change independently of this question.
        fields.remove("seq_num");
        fields.remove("usage_count");
    }
    crate::library::hash(row.to_string())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReviewItem {
    id: i64,
    revision: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReviewRequest {
    items: Vec<ReviewItem>,
    #[serde(default, rename = "expected_version_code")]
    _expected_version_code: Option<String>,
}

/// A read-only, all-or-nothing recheck under the same snapshot. Reject any
/// unsupported image claims rather than approving only the text by accident.
pub(in crate::library) fn check(c: &Connection, active: &str, input: &Value) -> Result<Value> {
    let bad_item = || bad("无效的题目修订信息。");
    let request: ReviewRequest = Deserialize::deserialize(input).map_err(|_| bad_item())?;
    if !(1..=30).contains(&request.items.len()) {
        return Err(bad("请核对 1 至 30 道已查看的题目。"));
    }
    let mut expected = BTreeMap::new();
    for item in request.items {
        if item.id <= 0
            || item.revision.len() != 64
            || !item
                .revision
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            || expected.insert(item.id, item.revision).is_some()
        {
            return Err(bad_item());
        }
    }
    let ids = expected.keys().copied().collect::<Vec<_>>();
    let rows = web::paper_rows(c, &ids, active)?;
    if rows.len() != ids.len()
        || rows.iter().any(|row| {
            let actual = revision(row);
            row["id"].as_i64().and_then(|id| expected.get(&id)) != Some(&actual)
        })
    {
        return Err(error(409, "审阅期间有题目已修改或删除，请重新查找后加入。"));
    }
    Ok(json!({"status":"success","checked_ids":ids}))
}
fn same_context(
    seed: &ProblemText,
    q: &ProblemText,
    first: &Candidate,
    second: &Candidate,
) -> bool {
    (!seed.topic.trim().is_empty() && seed.topic == q.topic && seed.chapter == q.chapter)
        || !first.main.is_disjoint(&second.main)
}
pub(in crate::library) fn find(c: &Connection, active: &str, input: &Value) -> Result<Value> {
    let qid = input["question_id"]
        .as_i64()
        .filter(|i| *i > 0)
        .ok_or_else(|| bad("请选择有效的题库原题。"))?;
    if let Some(val) = input.get("ai_review") {
        match val.as_bool() {
            Some(false) => (),
            Some(true) => return Err(bad("此入口仅支持本地变式查找，不会调用模型。")),
            None => return Err(bad("对照方式无效。")),
        }
    }
    let mut scope = input
        .as_object()
        .ok_or_else(|| bad("筛选条件须为对象。"))?
        .clone();
    for k in ["question_id", "ai_review"] {
        scope.remove(k);
    }
    let scope = Value::Object(scope);
    let plan = parse(&scope)?;
    let query = query(&scope, active, &plan)?;
    let seed = material(c, qid)?.ok_or_else(missing)?;
    // Seal the same projection used for candidate rows and adoption. The
    // editor's private revision is not part of a reviewed paper selection.
    let seed_row = web::paper_rows(c, &[qid], active)?
        .pop()
        .ok_or_else(missing)?;
    let seed_features = hydrate(c, &[qid], &[])?.pop().ok_or_else(missing)?;
    let seed_clues = clues(&seed.answer, &seed.review);
    let (mut filter, mut binds) =
        reader::paper_filter(c, &query).map_err(|_| bad("变式筛选条件无效，未扩大范围。"))?;
    let mut blocked = plan.exclude;
    if !blocked.contains(&qid) {
        blocked.push(qid);
    }
    in_set(&mut filter, &mut binds, "q.id", &blocked, true);
    let pool = neighborhood(c, qid, &seed)?.into_iter().collect::<Vec<_>>();
    // Empty IN is not equivalent to no filter.
    filter.push_str(" AND q.id IN (SELECT value FROM json_each(?))");
    binds.push(Sql::Text(json!(pool).to_string()));
    // Rank explicit links and rows containing a real clue before imposing the cap.
    // Only the bounded candidate pool gets parsed. SQL text can never grant a match.
    let terms: Vec<_> = seed_clues
        .values()
        .filter_map(|(_, p)| p["term"].as_str())
        .collect();
    let sql=format!("SELECT q.id FROM questions q WHERE {filter} ORDER BY (? != '' AND q.association_group_id=?) DESC, EXISTS(SELECT 1 FROM json_each(?) t WHERE instr(substr(q.answer_markdown,1,6000),t.value)>0 OR instr(substr(q.review,1,6000),t.value)>0) DESC, (? != '' AND q.category_knowledge=?) DESC, q.id DESC LIMIT {MAX_CANDIDATES}");
    let term_list = json!(terms).to_string();
    for s in [
        &seed.group,
        &seed.group,
        &term_list,
        &seed.topic,
        &seed.topic,
    ] {
        binds.push(Sql::Text(s.to_string()));
    }
    let mut stmt = c.prepare(&sql)?;
    let ids = stmt
        .query_map(params_from_iter(binds), |r| r.get::<_, i64>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut seen: HashSet<_> = hydrate(c, &blocked, &[])?
        .into_iter()
        .map(|q| q.key)
        .collect();
    let mut ranked = Vec::new();
    for q in hydrate(c, &ids, &[])? {
        let info = material(c, q.id)?.ok_or_else(missing)?;
        let ctx = same_context(&seed, &info, &seed_features, &q);
        let other = clues(&info.answer, &info.review);
        let mut reasons = vec![];
        let mut score = 0;
        if !seed.group.trim().is_empty() && seed.group == info.group {
            reasons.push(json!({"kind":"linked","label":"库内已关联"}));
            score += 100;
        }
        for kind in ["method", "pitfall"] {
            for (label, (k, left)) in &seed_clues {
                if k != kind {
                    continue;
                }
                let Some((_, right)) = other.get(label) else {
                    continue;
                };
                if [
                    "换元",
                    "配方法",
                    "构造函数",
                    "判别式",
                    "放缩法",
                    "分离参数",
                    "两边取对数",
                    "数学归纳法",
                    "定义域限制",
                    "区间端点取舍",
                ]
                .contains(&label.as_str())
                    && !ctx
                {
                    continue;
                }
                reasons.push(json!({"kind":kind,"label":label,"seed":left,"candidate":right}));
                score += if kind == "method" { 36 } else { 32 };
                break;
            }
        }
        let common: Vec<_> = seed_features
            .names
            .intersection(&q.names)
            .take(3)
            .cloned()
            .collect();
        if !q.has_image && !seed_features.has_image && same_shape(&seed.stem, &info.stem) {
            reasons.push(json!({"kind":"structure","label":"题干结构相近"}));
            score += 20;
        }
        if !common.is_empty() {
            if let Some(aux) = seed_features.aux.intersection(&q.aux).next() {
                reasons.push(json!({"kind":"points","label":format!("共同辅助考点 · {aux}")}));
                score += 12;
            }
        }
        if !reasons.is_empty() {
            ranked.push((
                std::cmp::Reverse(score),
                q.usage,
                q.id,
                q.key,
                json!({"reasons":reasons,"common_points":common}),
            ));
        }
    }
    ranked.sort_by_key(|x| (x.0, x.1, x.2));
    let ranked: Vec<_> = ranked
        .into_iter()
        .filter(|(_, _, _, key, _)| seen.insert(*key))
        .take(MAX_RESULTS)
        .collect();
    let ordered: Vec<_> = ranked.iter().map(|r| r.2).collect();
    let mut rows = web::paper_rows(c, &ordered, active)?;
    let mut matches: std::collections::HashMap<_, _> =
        ranked.into_iter().map(|r| (r.2, r.4)).collect();
    for row in &mut rows {
        row["selection_revision"] = revision(row).into();
        row["variant_match"] = matches
            .remove(&row["id"].as_i64().unwrap_or_default())
            .ok_or_else(missing)?;
    }
    rows.sort_by_key(|row| {
        ordered
            .iter()
            .position(|id| Some(*id) == row["id"].as_i64())
    });
    let mut seed = seed_row;
    seed["selection_revision"] = revision(&seed).into();
    Ok(
        json!({"status":"success","seed":seed,"data":rows,"candidate_count":ids.len(),"review_count":0}),
    )
}
