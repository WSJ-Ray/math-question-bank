use super::*;
pub(super) fn call(db: &ReadOnlyDatabase, a: &V, name: &str, configured: &V) -> R<V> {
    let c = db.connection();
    let page = num(a, "page", 1);
    let size = num(a, "page_size", if name == "get_paper" { 20 } else { 10 });
    let off = page
        .checked_sub(1)
        .and_then(|p| p.checked_mul(size))
        .ok_or(BAD)?;
    let sql_size = i64::try_from(size).map_err(|_| BAD)?;
    let sql_off = i64::try_from(off).map_err(|_| BAD)?;
    if name == "search_papers" {
        let q = st(a, "query", "");
        let typ = st(a, "paper_type", "");
        let where_clause=" WHERE (?1='' OR instr(lower(p.title),lower(?1))>0 OR instr(lower(coalesce(p.subtitle,'')),lower(?1))>0) AND (?2='' OR p.paper_type=?2)";
        let count: i64 = c
            .query_row(
                &format!("SELECT count(*) FROM papers p{where_clause}"),
                [q, typ],
                |r| r.get(0),
            )
            .map_err(|_| DB)?;
        let total = u64::try_from(count).map_err(|_| DB)?;
        let mut stmt=c.prepare(&format!("SELECT p.id,p.title,p.subtitle,p.paper_type,p.created_at,p.total_score,(SELECT count(*) FROM paper_questions pq WHERE pq.paper_id=p.id) FROM papers p{where_clause} ORDER BY p.created_at DESC,p.id DESC LIMIT ?3 OFFSET ?4")).map_err(|_|DB)?;
        // All user-supplied values, including search text, are bound parameters.
        let rows=stmt.query_map((q,typ,sql_size,sql_off),|r|Ok(json!({"paper_id":r.get::<_,i64>(0)?,"title":r.get::<_,String>(1)?,"subtitle":r.get::<_,Option<String>>(2)?,"paper_type":r.get::<_,Option<String>>(3)?,"created_at_utc":r.get::<_,Option<String>>(4)?,"total_score":r.get::<_,Option<i64>>(5)?,"question_count":r.get::<_,i64>(6)?}))).map_err(|_|DB)?.collect::<Result<Vec<_>,_>>().map_err(|_|DB)?;
        return Ok(
            json!({"items":rows,"page":page,"page_size":size,"total":total,"total_pages":total.div_ceil(size).max(1),"next_page":(off+size<total).then_some(page+1)}),
        );
    }
    let id = a["paper_id"].as_i64().ok_or(BAD)?;
    let mut data=c.query_row("SELECT title,subtitle,paper_type,total_score,created_at,metadata_json FROM papers WHERE id=?1",[id],|r|Ok((json!({"paper_id":id,"title":r.get::<_,String>(0)?,"subtitle":r.get::<_,Option<String>>(1)?,"paper_type":r.get::<_,Option<String>>(2)?,"total_score":r.get::<_,Option<i64>>(3)?,"created_at_utc":r.get::<_,Option<String>>(4)?}),r.get::<_,Option<String>>(5)?))).map_err(|_|"试卷不存在或暂不可读")?;
    let meta: V = serde_json::from_str(data.1.as_deref().unwrap_or("{}")).unwrap_or(V::Null);
    let mut stmt = c.prepare("SELECT pq.question_id,pq.score,q.question_type FROM paper_questions pq LEFT JOIN questions q ON q.id=pq.question_id WHERE pq.paper_id=?1 ORDER BY pq.order_index,pq.id").map_err(|_|DB)?;
    let mut rows = stmt.query_map([id],|r|{
        let qid=r.get::<_,i64>(0)?;
        let changes=&meta["question_overrides"][qid.to_string()];
        Ok(json!({"id":qid,"score":r.get::<_,Option<i64>>(1)?,"question_type":r.get::<_,Option<String>>(2)?,
            "page_break_after":changes["page_break_after"]==true,
            "has_content_override":changes["content_override"].as_str().is_some_and(|s|!s.is_empty())}))
    }).map_err(|_|DB)?.collect::<Result<Vec<_>,_>>().map_err(|_|DB)?;
    let total = rows.len() as u64;
    let types = rows
        .iter()
        .map(|row| row["question_type"].as_str().unwrap_or_default().to_owned())
        .collect::<Vec<_>>();
    let numbers = mathbank_paper::paper_numbers(
        data.0["paper_type"].as_str().unwrap_or_default(),
        &meta["section_order"],
        configured,
        &types,
    );
    for (row, number) in rows.iter_mut().zip(numbers) {
        row["paper_number"] = json!(number);
    }
    rows.sort_by_key(|row| row["paper_number"].as_u64().unwrap_or(u64::MAX));
    data.0["items"] = V::Array(
        rows.into_iter()
            .skip(sql_off as usize)
            .take(sql_size as usize)
            .collect(),
    );
    data.0["page"] = page.into();
    data.0["page_size"] = size.into();
    data.0["total"] = total.into();
    data.0["next_page"] = json!((off + size < total).then_some(page + 1));
    Ok(data.0)
}
