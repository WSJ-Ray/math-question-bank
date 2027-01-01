//! Only allowlisted, read-only operations against the selected library.
use crate::reader;
use mathbank_core::{files, paths::Project};
use mathbank_search::{catalog, details, reader as search};
use mathbank_storage::readonly::ReadOnlyDatabase;
use serde_json::{json, Value as V};
use std::{
    collections::{BTreeMap, BinaryHeap},
    hash::{DefaultHasher, Hash, Hasher},
    sync::OnceLock,
    time::{Duration, Instant, SystemTime},
};
mod papers;
mod plan;
type R<T> = Result<T, &'static str>;
const BAD: &str = "参数不符合工具说明，请核对名称、范围和类型";
const DB: &str = "题库读取失败，请核对所选题库和版本";
fn registry() -> &'static Vec<V> {
    static RULES: OnceLock<Vec<V>> = OnceLock::new();
    RULES.get_or_init(|| {
        serde_json::from_str(include_str!("tools.json")).expect("built-in tool schemas")
    })
}
pub(super) fn list() -> &'static [V] {
    registry()
}
pub(super) fn known(name: &str) -> bool {
    registry().iter().any(|s| s["name"] == name)
}
fn valid(v: &V, s: &V) -> bool {
    if s["enum"].as_array().is_some_and(|a| !a.contains(v)) {
        return false;
    }
    match s["type"].as_str() {
        Some("boolean") => v.is_boolean(),
        Some("integer") => v.as_i64().is_some_and(|n| {
            n >= s["minimum"].as_i64().unwrap_or(i64::MIN)
                && n <= s["maximum"].as_i64().unwrap_or(i64::MAX)
        }),
        Some("string") => v.as_str().is_some_and(|t| {
            let n = t.chars().count() as u64;
            !t.contains('\0')
                && n >= s["minLength"].as_u64().unwrap_or(0)
                && n <= s["maxLength"].as_u64().unwrap_or(u64::MAX)
        }),
        Some("array") => v.as_array().is_some_and(|a| {
            (a.len() as u64) >= s["minItems"].as_u64().unwrap_or(0)
                && (a.len() as u64) <= s["maxItems"].as_u64().unwrap_or(u64::MAX)
                && a.iter().enumerate().all(|(i, x)| {
                    valid(x, &s["items"]) && (s["uniqueItems"] != true || !a[..i].contains(x))
                })
        }),
        Some("object") => v.as_object().is_some_and(|o| {
            s["required"]
                .as_array()
                .into_iter()
                .flatten()
                .all(|k| k.as_str().is_some_and(|k| o.contains_key(k)))
                && o.iter()
                    .all(|(k, x)| s["properties"].get(k).is_some_and(|t| valid(x, t)))
        }),
        _ => false,
    }
}
fn num(v: &V, k: &str, d: u64) -> u64 {
    v[k].as_u64().unwrap_or(d)
}
fn st<'a>(v: &'a V, k: &str, d: &'a str) -> &'a str {
    v[k].as_str().unwrap_or(d)
}
fn verified(root: &Project) -> R<()> {
    let m = root.database().symlink_metadata().map_err(|_| DB)?;
    if !m.is_file() || files::linked(&m) {
        return Err(DB);
    }
    match root.data_backup().symlink_metadata() {
        Ok(_) => {
            files::descend(root.root(), &root.data_backup(), false).map_err(|_| DB)?;
            match root.custom_metadata().symlink_metadata() {
                Ok(m) if !m.is_file() || files::linked(&m) || m.len() > 4 * 1024 * 1024 => {
                    return Err(DB)
                }
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(DB),
                _ => (),
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
        Err(_) => return Err(DB),
    }
    Ok(())
}
fn query(a: &V, active: &str) -> search::Query {
    let mut q = search::Query {
        page: num(a, "page", 1) as u32,
        page_size: num(a, "page_size", 10) as u32,
        active_version_code: active.into(),
        ..Default::default()
    };
    for (k, v) in [
        ("query", &mut q.query),
        ("qtype", &mut q.question_type),
        ("difficulty", &mut q.difficulty),
        ("source", &mut q.source),
        ("compulsory", &mut q.compulsory),
        ("chapter", &mut q.chapter),
        ("knowledge", &mut q.knowledge),
        ("knowledge_query", &mut q.knowledge_query),
        ("version_code", &mut q.version_code),
        ("sort", &mut q.sort),
        ("knowledge_point_mode", &mut q.knowledge_point_mode),
        ("knowledge_point_role", &mut q.knowledge_point_role),
        ("knowledge_point_status", &mut q.knowledge_point_status),
    ] {
        if let Some(s) = a[k].as_str() {
            *v = s.trim().into();
        }
    }
    q.knowledge_point_unlabeled = a["unlabeled"].as_bool().unwrap_or(false);
    q.knowledge_point_codes = a["knowledge_point_codes"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|v| v.as_str().unwrap_or("").to_owned())
        .collect();
    q.search_rules = a["search_rules"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| search::SearchRule {
            field: st(r, "field", "all").into(),
            operator: st(r, "operator", "include").into(),
            keyword: st(r, "keyword", "").into(),
        })
        .collect();
    q
}
fn candidate(db: &ReadOnlyDatabase, q: &search::Query) -> R<V> {
    search::agent_search(db.connection(), q, "candidate", false, true).map_err(|_| DB)
}
fn get(db: &ReadOnlyDatabase, a: &V, active: &str) -> R<V> {
    if a.get("ids").is_some() == a.get("seq_nums").is_some() {
        return Err(BAD);
    }
    let ids = a["ids"]
        .as_array()
        .or_else(|| a["seq_nums"].as_array())
        .ok_or(BAD)?
        .iter()
        .map(|i| i.as_i64().ok_or(BAD))
        .collect::<R<Vec<_>>>()?;
    let requested = st(a, "profile", "teaching");
    let student = requested == "student";
    let profile = if student { "teaching" } else { requested };
    let f = if a.get("ids").is_some() {
        details::get_questions
    } else {
        details::get_questions_by_sequences
    };
    let mut data = f(
        db.connection(),
        &ids,
        profile,
        !student,
        st(a, "version_code", active),
        active,
        true,
    )
    .map_err(|_| DB)?;
    data["profile"] = json!(requested);
    for q in data["items"].as_array_mut().into_iter().flatten() {
        let o = q.as_object_mut().ok_or(DB)?;
        // Positive projection: no solution, evaluation, evidence, or teacher-only assets.
        if student {
            o.retain(|k, _| {
                matches!(
                    k.as_str(),
                    "id" | "seq_num"
                        | "content"
                        | "question_type"
                        | "difficulty"
                        | "source"
                        | "version_code"
                        | "category_compulsory"
                        | "category_chapter"
                        | "category_knowledge"
                )
            });
        } else {
            o.remove("tikz_reference_image_path");
            o.remove("image_paths");
            if let Some(assets) = o.get_mut("assets").and_then(V::as_array_mut) {
                assets.retain_mut(|asset| {
                    if let Some(roles) = asset.get_mut("roles").and_then(V::as_array_mut) {
                        roles.retain(|role| {
                            matches!(role.as_str(), Some("content" | "answer" | "review"))
                        });
                        !roles.is_empty()
                    } else {
                        false
                    }
                });
            }
            for k in ["content_tikz_assets", "answer_tikz_assets"] {
                if let Some(assets) = o.get_mut(k).and_then(V::as_array_mut) {
                    for asset in assets {
                        if let Some(fields) = asset.as_object_mut() {
                            fields.retain(|k, _| k == "image_path" || k == "tikz_code");
                        }
                    }
                }
            }
        }
    }
    Ok(data)
}
fn aggregate(db: &ReadOnlyDatabase, a: &V, mut q: search::Query, sample: bool) -> R<V> {
    q.page = 1;
    q.page_size = 100;
    let mut data = candidate(db, &q)?;
    let total = data["total"].as_u64().ok_or(DB)?;
    let groups = a["group_by"].as_array().cloned().unwrap_or_default();
    if !sample && groups.is_empty() {
        return Ok(json!({"total":total,"group_by":[],"groups":[]}));
    }
    let seed = a["seed"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| format!("{:?}", SystemTime::now()));
    let n = num(a, "sample_size", 1) as usize;
    let mut counts = BTreeMap::<Vec<String>, usize>::new();
    let mut picked = BinaryHeap::<(u64, i64, usize)>::new();
    let mut items: Vec<V> = Vec::new();
    let start = Instant::now();
    loop {
        for item in data["items"].as_array().ok_or(DB)? {
            if sample {
                let id = item["id"].as_i64().ok_or(DB)?;
                let mut h = DefaultHasher::new();
                seed.hash(&mut h);
                id.hash(&mut h);
                let rank = h.finish();
                if items.len() < n {
                    picked.push((rank, id, items.len()));
                    items.push(item.clone());
                } else if picked.peek().is_some_and(|(r, c, _)| (rank, id) < (*r, *c)) {
                    let (_, _, i) = picked.pop().ok_or(DB)?;
                    items[i] = item.clone();
                    picked.push((rank, id, i));
                }
            } else {
                let key = groups
                    .iter()
                    .map(|k| {
                        let name = match k.as_str() {
                            Some("type") => "question_type",
                            Some("compulsory") => "category_compulsory",
                            Some("chapter") => "category_chapter",
                            Some("knowledge") => "category_knowledge",
                            Some("difficulty") => "difficulty",
                            _ => "source",
                        };
                        item[name].as_str().unwrap_or("").to_owned()
                    })
                    .collect();
                *counts.entry(key).or_default() += 1;
            }
        }
        let Some(next) = data["next_page"].as_u64() else {
            break;
        };
        if start.elapsed() > Duration::from_secs(40) {
            return Err("统计时间超限，请缩小筛选范围");
        }
        q.page = u32::try_from(next).map_err(|_| DB)?;
        data = candidate(db, &q)?;
    }
    if sample {
        let rows = picked
            .into_sorted_vec()
            .into_iter()
            .map(|(_, _, i)| items[i].take())
            .collect::<Vec<_>>();
        return Ok(json!({"total":total,"sample_size":rows.len(),"items":rows}));
    }
    let limit = num(a, "limit", 10);
    let page = num(a, "page", 1);
    let size = counts.len();
    let mut values: Vec<_> = counts.into_iter().collect();
    values.sort_by(|(ka, ca), (kb, cb)| cb.cmp(ca).then_with(|| ka.cmp(kb)));
    let rows = values
        .into_iter()
        .skip(((page - 1) * limit) as usize)
        .take(limit as usize)
        .map(|(k, n)| json!({"values":k,"count":n}))
        .collect::<Vec<_>>();
    Ok(
        json!({"total":total,"group_by":groups,"groups":rows,"groups_total":size,"page":page,"limit":limit}),
    )
}
pub(super) fn call(root: &Project, name: &str, a: &V) -> R<V> {
    let schema = registry().iter().find(|s| s["name"] == name).ok_or(BAD)?;
    if !valid(a, &schema["inputSchema"]) {
        return Err(BAD);
    }
    if name == "get_shared_cart" {
        verified(root)?;
        return mathbank_api::mcp_cart::read(
            root,
            st(a, "cart_id", ""),
            num(a, "page", 1) as usize,
            num(a, "page_size", 5) as usize,
            num(a, "content_offset", 0) as usize,
        );
    }
    verified(root)?;
    let db = reader::read_database(root).map_err(|_| DB)?;
    let meta = reader::metadata(root);
    let active = reader::active_version(&meta).map_err(|_| DB)?;
    let mut q = query(a, &active);
    match name {
        "get_capabilities" => {
            let mut cap = reader::capabilities(root).map_err(|_| DB)?;
            cap["default_page_size"] = 10.into();
            cap["max_page_size"] = 20.into();
            cap["max_batch_size"] = 10.into();
            cap["detail_profiles"] = json!(["teaching", "evidence", "student"]);
            cap["supports_paper_drafts"] = false.into();
            Ok(cap)
        }
        "search_knowledge_points" => catalog::knowledge_points(
            db.connection(),
            st(a, "query", ""),
            st(a, "version_code", &active),
            st(a, "compulsory", ""),
            st(a, "chapter", ""),
            st(a, "knowledge", ""),
            num(a, "limit", 10) as u32,
            num(a, "offset", 0),
        )
        .map_err(|_| DB),
        "search_questions" => candidate(&db, &q),
        "get_questions" => get(&db, a, &active),
        "get_related_questions" => {
            if a.get("id").is_some() == a.get("seq_num").is_some() {
                return Err(BAD);
            }
            let id = if let Some(id) = a["id"].as_i64() {
                id
            } else {
                let seq = a["seq_num"].as_i64().ok_or(BAD)?;
                details::sequence_map(db.connection())
                    .map_err(|_| DB)?
                    .into_iter()
                    .find_map(|(id, n)| (n == seq).then_some(id))
                    .ok_or("找不到网页题号")?
            };
            q.related_to = Some(id);
            candidate(&db, &q)
        }
        "sample_questions" | "get_statistics" => aggregate(&db, a, q, name == "sample_questions"),
        "search_papers" | "get_paper" => papers::call(&db, a, name, &meta["question_types"]),
        "plan_paper" => plan::plan(&db, a, &active),
        "get_import_catalog" => {
            let tree = meta["curriculum"]
                .as_object()
                .ok_or("没有已配置的教材目录")?;
            let book = st(a, "compulsory", "");
            let mut v = serde_json::Map::new();
            if book.is_empty() {
                for (k, c) in tree {
                    v.insert(
                        k.into(),
                        json!(c.as_object().ok_or(DB)?.keys().collect::<Vec<_>>()),
                    );
                }
            } else {
                v.insert(
                    book.into(),
                    tree.get(book).ok_or("找不到该教材册名")?.clone(),
                );
            }
            Ok(json!({"curriculum":v,"version_code":active}))
        }
        _ => Err(BAD),
    }
}
/// Images are never read by a caller-supplied path. Work from the current
/// database snapshot, validated role and question ID; re-encode to strip metadata.
pub(super) fn picture(root: &Project, a: &V) -> R<(V, V)> {
    use base64::Engine;
    use std::io::Read;
    let schema = registry()
        .iter()
        .find(|s| s["name"] == "get_question_images")
        .ok_or(BAD)?;
    if !valid(a, &schema["inputSchema"]) || a.get("id").is_some() == a.get("seq_num").is_some() {
        return Err(BAD);
    }
    verified(root)?;
    let db = reader::read_database(root).map_err(|_| DB)?;
    let seq = details::sequence_map(db.connection()).map_err(|_| DB)?;
    let id = if let Some(id) = a["id"].as_i64() {
        id
    } else {
        let n = a["seq_num"].as_i64().ok_or(BAD)?;
        seq.iter()
            .find_map(|(id, k)| (*k == n).then_some(*id))
            .ok_or(BAD)?
    };
    let row = details::read_rows(db.connection(), &[id])
        .map_err(|_| DB)?
        .pop()
        .ok_or("题目不存在")?;
    let role = st(a, "role", "content");
    let index = num(a, "index", 1) as usize;
    // Recompute per-role order, not the order in which an image happened to
    // appear in another role. Only the content role can contain orphan uploads.
    let all = details::image_roles(&row);
    let mut projection = json!({});
    let keys: &[&str] = match role {
        "content" => &["content", "content_tikz_assets"],
        "answer" => &["answer_markdown", "answer_tikz_assets"],
        _ => &["review"],
    };
    for k in keys {
        projection[*k] = row[*k].clone();
    }
    let roles = details::image_roles(&projection);
    let mut urls: Vec<&str> = roles
        .iter()
        .filter_map(|(url, roles)| roles.iter().any(|r| r == role).then_some(url.as_str()))
        .collect();
    for (url, rs) in &all {
        if rs.iter().any(|r| r == role) && !urls.contains(&url.as_str()) {
            urls.push(url);
        }
    }
    let url = *urls.get(index - 1).ok_or("该用途没有此序号的图片")?;
    let assets = mathbank_assets::Assets::from(root);
    let handle =
        mathbank_assets::lifecycle::export_file(&assets, url).map_err(|_| "该配图不可读")?;
    let mut policy = mathbank_core::config::Policy::resolve(&Default::default());
    policy.image_pixels = policy.image_pixels.min(16_000_000);
    policy.normalized_image_bytes = policy.normalized_image_bytes.min(4 * 1024 * 1024);
    let limit = u64::from(policy.image_upload_bytes);
    if handle.metadata().map_err(|_| DB)?.len() > limit {
        return Err("配图过大");
    }
    let mut raw = Vec::new();
    handle
        .take(limit + 1)
        .read_to_end(&mut raw)
        .map_err(|_| "读取配图失败")?;
    let img =
        mathbank_assets::upload::normalize(&raw, &policy).map_err(|_| "该图太大或格式不受支持")?;
    if img.bytes.len() > 4 * 1024 * 1024 {
        return Err("转换后配图过大");
    }
    let mime = if img.extension == "jpg" {
        "image/jpeg"
    } else {
        "image/png"
    };
    let b64 = base64::engine::general_purpose::STANDARD.encode(img.bytes);
    Ok((
        json!({"id":id,"seq_num":seq.get(&id),"role":role,"index":index,"total":urls.len(),"width":img.width,"height":img.height,"has_vector":false}),
        json!({"type":"image","mimeType":mime,"data":b64}),
    ))
}
