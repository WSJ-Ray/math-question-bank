//! Read-only quota matching. Treat known variants as one resource. Each group
//! needs no more than the total number of distinct slots to find a maximum match.
use super::*;
use std::collections::{BTreeSet, HashMap, HashSet};
type Edge = (String, i64);
fn assign(
    slot: usize,
    slots: &[usize],
    pools: &[Vec<Edge>],
    visited: &mut HashSet<String>,
    owners: &mut HashMap<String, usize>,
    chosen: &mut [Option<i64>],
) -> bool {
    for (key, id) in &pools[slots[slot]] {
        if !visited.insert(key.clone()) {
            continue;
        }
        let prev = owners.get(key).copied();
        if prev.is_none_or(|other| assign(other, slots, pools, visited, owners, chosen)) {
            owners.insert(key.clone(), slot);
            chosen[slot] = Some(*id);
            return true;
        }
    }
    false
}
fn selection(pools: &[Vec<Edge>], groups: &[V]) -> Vec<Vec<i64>> {
    let slots: Vec<usize> = groups
        .iter()
        .enumerate()
        .flat_map(|(g, q)| std::iter::repeat_n(g, num(q, "count", 1) as usize))
        .collect();
    let mut order: Vec<usize> = (0..slots.len()).collect();
    order.sort_by_key(|&s| pools[slots[s]].len());
    let mut owners = HashMap::new();
    let mut chosen = vec![None; slots.len()];
    for s in order {
        assign(
            s,
            &slots,
            pools,
            &mut HashSet::new(),
            &mut owners,
            &mut chosen,
        );
    }
    let mut groups = vec![vec![]; groups.len()];
    for (slot, id) in chosen.iter().enumerate() {
        if let Some(id) = id {
            groups[slots[slot]].push(*id);
        }
    }
    groups
}
fn rank(seed: &str, g: usize, id: i64) -> u64 {
    let mut h = DefaultHasher::new();
    seed.hash(&mut h);
    g.hash(&mut h);
    id.hash(&mut h);
    h.finish()
}
pub(super) fn plan(db: &ReadOnlyDatabase, a: &V, active: &str) -> R<V> {
    let c = db.connection();
    let groups = a["groups"].as_array().ok_or(BAD)?;
    let target = groups
        .iter()
        .map(|g| num(g, "count", 1) as usize)
        .sum::<usize>();
    if target > 100 {
        return Err("各组共计最多 100 道题");
    }
    let avoid = a["avoid_related"].as_bool().unwrap_or(true);
    let used = a["used_in_papers"].as_bool();
    let seed = a["seed"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| format!("{:?}", SystemTime::now()));
    let mut omitted = BTreeSet::new();
    let mut omitted_groups = BTreeSet::new();
    let mut membership = BTreeSet::new();
    for id in a["exclude_ids"].as_array().into_iter().flatten() {
        let id = id.as_i64().ok_or(BAD)?;
        let group = c
            .query_row(
                "SELECT trim(association_group_id) FROM questions WHERE id=?",
                [id],
                |r| r.get::<_, Option<String>>(0),
            )
            .map_err(|_| "要排除的题目不存在")?;
        omitted.insert(id);
        if let Some(g) = group.filter(|g| !g.is_empty()) {
            omitted_groups.insert(g);
        }
    }
    for paper in a["exclude_paper_ids"].as_array().into_iter().flatten() {
        let id = paper.as_i64().ok_or(BAD)?;
        let found: bool = c
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM papers WHERE id=?)",
                [id],
                |r| r.get(0),
            )
            .map_err(|_| DB)?;
        if !found {
            return Err("要排除的试卷不存在");
        }
        let mut query=c.prepare("SELECT q.id,trim(q.association_group_id) FROM paper_questions pq JOIN questions q ON pq.question_id=q.id WHERE paper_id=?").map_err(|_|DB)?;
        for row in query
            .query_map([id], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?))
            })
            .map_err(|_| DB)?
        {
            let (id, g) = row.map_err(|_| DB)?;
            omitted.insert(id);
            if let Some(g) = g.filter(|g| !g.is_empty()) {
                omitted_groups.insert(g);
            }
        }
    }
    if used.is_some() {
        let mut query=c.prepare("SELECT DISTINCT q.id,trim(q.association_group_id) FROM paper_questions pq JOIN papers p ON p.id=pq.paper_id JOIN questions q ON q.id=pq.question_id").map_err(|_|DB)?;
        for row in query
            .query_map([], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?))
            })
            .map_err(|_| DB)?
        {
            let (id, g) = row.map_err(|_| DB)?;
            membership.insert(id);
            if used == Some(false) {
                if let Some(g) = g.filter(|g| !g.is_empty()) {
                    omitted_groups.insert(g);
                }
            }
        }
    }
    let mut pools = Vec::new();
    let mut summaries = Vec::new();
    let now = Instant::now();
    for (g, quota) in groups.iter().enumerate() {
        let mut q = query(quota, active);
        q.page = 1;
        q.page_size = 100;
        let mut best = HashMap::<String, (u64, i64)>::new();
        let mut hits = 0;
        loop {
            if now.elapsed() > Duration::from_secs(40) {
                return Err("选题超时，请缩小各组筛选条件");
            }
            let data = candidate(db, &q)?;
            for item in data["items"].as_array().ok_or(DB)? {
                let id = item["id"].as_i64().ok_or(DB)?;
                let variant = st(item, "association_group_id", "").trim();
                if omitted.contains(&id)
                    || used.is_some_and(|yes| yes != membership.contains(&id))
                    || (avoid && !variant.is_empty() && omitted_groups.contains(variant))
                {
                    continue;
                }
                if ["has_answer", "has_review"].iter().any(|k| {
                    quota[*k]
                        .as_bool()
                        .is_some_and(|b| item[*k].as_bool() != Some(b))
                }) {
                    continue;
                }
                hits += 1;
                let key = if avoid && !variant.is_empty() {
                    format!("g:{variant}")
                } else {
                    format!("q:{id}")
                };
                let pair = (rank(&seed, g, id), id);
                best.entry(key)
                    .and_modify(|x| {
                        if pair < *x {
                            *x = pair;
                        }
                    })
                    .or_insert(pair);
            }
            let Some(next) = data["next_page"].as_u64() else {
                break;
            };
            q.page = u32::try_from(next).map_err(|_| DB)?;
        }
        let distinct = best.len();
        let mut pool: Vec<_> = best.into_iter().collect();
        pool.sort_by_key(|(_, pair)| *pair);
        pool.truncate(target);
        pools.push(pool.into_iter().map(|(k, (_, id))| (k, id)).collect());
        summaries.push(json!({"group":g+1,"label":st(quota,"label",""),"requested":num(quota,"count",1),"score":num(quota,"score",5),"candidate_count":hits,"distinct_count":distinct}));
    }
    let matches = selection(&pools, groups);
    let mut ids = Vec::new();
    let mut scores = Vec::new();
    for (g, picks) in matches.into_iter().enumerate() {
        summaries[g]["shortfall"] = json!(num(&groups[g], "count", 1) - picks.len() as u64);
        summaries[g]["selected"] = json!(picks.len());
        summaries[g]["ids"] = json!(picks);
        ids.extend(picks.iter().copied());
        scores.extend(std::iter::repeat_n(
            num(&groups[g], "score", 5),
            picks.len(),
        ));
    }
    let items = if ids.is_empty() {
        json!([])
    } else {
        details::get_questions(c, &ids, "candidate", false, active, active, true).map_err(|_| DB)?
            ["items"]
            .take()
    };
    let mut v = json!({"groups":summaries,"items":items,"requested":target,"selected":ids.len(),"total_score":scores.iter().sum::<u64>(),"complete":ids.len()==target,"seed":seed,"avoid_related":avoid,"associations_available":true});
    if ids.len() == target {
        v["selection"] = json!({"ids":ids,"scores":scores});
    } else {
        v["note"] = "候选不足或重叠，已列出各组缺口；未放宽条件。".into();
    }
    Ok(v)
}
#[test]
fn overlapping_groups_reassign_without_false_shortfall() {
    let groups = vec![json!({"count":1}), json!({"count":1})];
    let pools = vec![
        vec![("a".into(), 1), ("b".into(), 2)],
        vec![("a".into(), 1)],
    ];
    assert_eq!(selection(&pools, &groups), vec![vec![2], vec![1]]);
    let variant = vec![vec![("g:only".into(), 1)], vec![("g:only".into(), 2)]];
    assert_eq!(
        selection(&variant, &groups)
            .iter()
            .map(Vec::len)
            .sum::<usize>(),
        1
    );
}
