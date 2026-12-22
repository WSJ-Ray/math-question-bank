use mathbank_api::library::{handles, Library};
use mathbank_core::paths::Project;
use serde_json::{json, Value};

fn setup() -> (tempfile::TempDir, Library) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp
        .path()
        .join(".system_generated/native-validation/p5-test");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(
        root.join(".mathbank-lab"),
        "7522ac3aa20f3cfe58eec81697a5934f3568fe8a",
    )
    .unwrap();
    let service = Library::open_lab(Project::open(&root).unwrap()).unwrap();
    (tmp, service)
}

fn add(s: &Library, stem: &str, answer: &str, review: &str) -> i64 {
    let q = s.request("POST","/api/questions",&json!({"content":stem,"question_type":"detailed_answer","difficulty":"normal","expected_version_code":"A","answer_markdown":answer,"review":review}),None).unwrap();
    q["question"]["id"].as_i64().unwrap()
}

#[test]
fn local_variants_are_scoped_explainable_and_read_only() {
    let (_tmp, s) = setup();
    let original = add(
        &s,
        "求加权数列的前 n 项和。",
        "先用错位相减，再整理等式。",
        "注意分母不能为零。",
    );
    let method = add(&s, "计算另一组数列的利息。", "用错位相减消去大部分项。", "");
    let pitfall = add(&s, "解分式方程。", "分别求解。", "易错点：分母不能为零。");
    let excluded = add(&s, "已入卷的一道题。", "用错位相减法。", "");
    add(
        &s,
        "不同考题。",
        "此题不用错位相减。",
        "<!-- 注意分母不能为零。 -->",
    );
    let call = |v: Value| s.request("POST", "/api/paper/variants", &v, None);
    let req = json!({"question_id":original,"exclude_ids":[excluded],"expected_version_code":"A"});
    let hits = call(req.clone()).unwrap();
    assert!(handles("POST", "/api/paper/variants"));
    assert_eq!(hits["seed"]["id"], original);
    let hits = hits["data"].as_array().unwrap();
    assert_eq!(hits.len(), 2);
    for (id, kind) in [(method, "method"), (pitfall, "pitfall")] {
        let row = hits.iter().find(|q| q["id"] == id).unwrap();
        let proof = &row["variant_match"]["reasons"][0];
        assert_eq!(proof["kind"], kind);
        assert!(row[proof["candidate"]["field"].as_str().unwrap()]
            .as_str()
            .unwrap()
            .contains(proof["candidate"]["quote"].as_str().unwrap()));
        assert_eq!(row["usage_count"], 0);
        assert!(row["selection_revision"]
            .as_str()
            .is_some_and(|s| s.len() == 64));
    }
    let scoped = call(json!({"question_id":original,"keyword":"利息"})).unwrap();
    assert_eq!(scoped["data"].as_array().unwrap().len(), 1);
    assert_eq!(scoped["data"][0]["id"], method);
    for v in [
        json!({"question_id":false}),
        json!({"question_id":"1"}),
        json!({"question_id":original,"ai_review":true}),
        json!({"question_id":original,"exclude_ids":[false]}),
    ] {
        assert_eq!(call(v).unwrap_err().0, 400);
    }
    assert_eq!(
        call(json!({"question_id":original,"expected_version_code":"stale"}))
            .unwrap_err()
            .0,
        409
    );
    assert_eq!(call(json!({"question_id":9999999})).unwrap_err().0, 404);
}

#[test]
fn variant_adoption_rechecks_all_rows_without_repeating_recommendation() {
    let (_tmp, s) = setup();
    let seed = add(&s, "合成题甲。", "先用错位相减，再展开。", "");
    let targeted = add(&s, "合成题乙。", "可用错位相减。", "");
    let route = "/api/paper/check-selection";
    let hits = s
        .request(
            "POST",
            "/api/paper/variants",
            &json!({"question_id":seed}),
            None,
        )
        .unwrap();
    assert_eq!(hits["data"][0]["id"], targeted);
    let body = json!({"expected_version_code":"A","items":[
        {"id":seed,"revision":hits["seed"]["selection_revision"]},
        {"id":targeted,"revision":hits["data"][0]["selection_revision"]}
    ]});
    let check = |v: &Value| s.request("POST", route, v, None);
    assert!(handles("POST", route));
    assert_eq!(
        check(&body).unwrap()["checked_ids"],
        json!([seed, targeted])
    );
    for malformed in [
        json!({"items":[]}),
        json!({"items":[body["items"][0], body["items"][0]]}),
        json!({"items":[{"id":targeted,"revision":"X".repeat(64)}]}),
        json!({"items":[{"id":targeted,"revision":body["items"][1]["revision"],"image_hashes":[]}]}),
    ] {
        assert_eq!(check(&malformed).unwrap_err().0, 400);
    }
    let mut wrong_book = body.clone();
    wrong_book["expected_version_code"] = "B".into();
    assert_eq!(check(&wrong_book).unwrap_err().0, 409);
    let target_path = format!("/api/questions/{targeted}");
    s.request(
        "PUT",
        &target_path,
        &json!({"content":"合成题乙。","answer_markdown":"先错位相减，再检查。","question_type":"detailed_answer","difficulty":"normal","expected_version_code":"A"}),
        None,
    )
    .unwrap();
    assert_eq!(check(&body).unwrap_err().0, 409);
    let mut missing = body.clone();
    missing["items"][1]["id"] = 12345678.into();
    assert_eq!(check(&missing).unwrap_err().0, 409);
    assert_eq!(
        s.request("GET", &target_path, &Value::Null, None).unwrap()["usage_count"],
        0
    );
}
