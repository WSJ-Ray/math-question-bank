use mathbank_api::library::Library;
use mathbank_core::paths::Project;
use mathbank_storage::{readonly::ReadOnlyDatabase, schema};
use serde_json::{json, Value};

#[test]
fn document_lifetime_lock_excludes_deletion_and_draft_changes() {
    use mathbank_core::files;
    use mathbank_document::{lease::ProjectLease, DocumentPaths};
    let (_lab, root, _service) = setup();
    let id = "709af231-fd8f-4c41-8500-f724719c243e";
    let dir = DocumentPaths::from(&root).projects;
    fs::create_dir_all(dir.join(".locks")).unwrap();
    fs::create_dir(dir.join(id)).unwrap();
    let open = |suffix: &str| {
        files::lock_handle(&dir.join(".locks").join(format!("{id}.{suffix}"))).unwrap()
    };
    let (lease, mutex) = (open("lease"), open("lock"));
    let first = ProjectLease::acquire(&root, id, false).unwrap();
    lease.try_lock_shared().unwrap();
    lease.unlock().unwrap();
    assert!(matches!(
        lease.try_lock(),
        Err(fs::TryLockError::WouldBlock)
    ));
    assert!(matches!(
        mutex.try_lock(),
        Err(fs::TryLockError::WouldBlock)
    ));
    drop(first);
    let exclusive = ProjectLease::acquire(&root, id, true).unwrap();
    assert!(matches!(
        lease.try_lock_shared(),
        Err(fs::TryLockError::WouldBlock)
    ));
    drop(exclusive);
    lease.try_lock().unwrap();
    mutex.try_lock().unwrap();
    assert!(ProjectLease::acquire(&root, "../bad", false).is_err());
}

#[test]
fn invalid_settings_preserve_comments_and_masked_secrets() {
    let (_lab, root, service) = setup();
    fs::write(
        root.environment(),
        "# keep\nCUSTOM_TEST=abc\nDEEPSEEK_API_KEY=synthetic-only\n",
    )
    .unwrap();
    let conf = get(&service, "/api/settings");
    assert_eq!(conf["deepseek_key"], "synt••••only");
    let mut fields =
        json!({"deepseek_key":conf["deepseek_key"],"prefer_solve_model":"custom model (high)"});
    service
        .request("POST", "/api/settings/save", &fields, None)
        .unwrap();
    let before = fs::read_to_string(root.environment()).unwrap();
    assert!(before.contains("# keep\nCUSTOM_TEST=abc\nDEEPSEEK_API_KEY=synthetic-only\n"));
    for value in ["first\nsecond", "first\rsecond", "bad\0"] {
        fields["prefer_solve_model"] = value.into();
        assert_eq!(
            service
                .request("POST", "/api/settings/save", &fields, None)
                .unwrap_err()
                .0,
            400
        );
        assert_eq!(fs::read_to_string(root.environment()).unwrap(), before);
    }
}
use std::{fs, sync::Arc};

fn setup() -> (tempfile::TempDir, Project, Library) {
    let temp = tempfile::tempdir().unwrap();
    let root = temp
        .path()
        .join(".system_generated/native-validation/p5-test");
    fs::create_dir_all(&root).unwrap();
    fs::write(
        root.join(".mathbank-lab"),
        "7522ac3aa20f3cfe58eec81697a5934f3568fe8a",
    )
    .unwrap();
    let project = Project::open(&root).unwrap();
    let service = Library::open_lab(project.clone()).unwrap();
    (temp, project, service)
}
fn form(content: &str) -> Value {
    json!({"content":content,"question_type":"detailed_answer","difficulty":"normal","expected_version_code":"A"})
}
fn post(s: &Library, v: &Value) -> Value {
    s.request("POST", "/api/questions", v, None).unwrap()["question"].clone()
}
fn get(s: &Library, path: &str) -> Value {
    s.request("GET", path, &Value::Null, None).unwrap()
}

#[test]
fn visible_phrase_filters_agree_for_association_share_and_source() {
    let (_lab, root, s) = setup();
    for (stem, source) in [
        ("题目甲", "卷_甲 100%"),
        ("另一题 hidden-name", "卷乙甲 100分"),
        ("另一道题", "其他"),
        ("演示文字", "其他"),
    ] {
        let mut q = form(stem);
        q["source"] = source.into();
        post(&s, &q);
    }
    // Include saved historical markup without creating or opening real images.
    let db = rusqlite::Connection::open(root.database()).unwrap();
    db.execute(
        "UPDATE questions SET content=? WHERE id=1",
        ["题目 ![图上文字](/static/uploads/hidden-name.png)"],
    )
    .unwrap();
    db.execute(
        "UPDATE questions SET answer_markdown=? WHERE id=2",
        ["代码示范 `![](/static/uploads/sample-7.png)`"],
    )
    .unwrap();
    db.execute(
        "UPDATE questions SET review=? WHERE id=3",
        [r#"<img src="/static/uploads/sample-7.png">"#],
    )
    .unwrap();
    db.execute(
        "UPDATE questions SET content=? WHERE id=4",
        [r"题图 \IncludeGraphics[width=4cm]{/static/uploads/hidden-name.png}"],
    )
    .unwrap();
    drop(db);
    for phrase in ["卷_甲", "100%25"] {
        let path = format!("/api/questions?source={phrase}");
        assert_eq!(get(&s, &path).as_array().unwrap().len(), 1);
        assert_eq!(get(&s, &format!("{path}&page=1"))["total"], 1);
        assert_eq!(get(&s, &path)[0]["id"], 1);
    }
    for (term, id) in [
        ("hidden-name", 2),
        ("图上文字", 1),
        ("卷_甲", 1),
        ("题图", 4),
    ] {
        let result = get(
            &s,
            &format!("/api/questions/association-candidates?q={term}&page=40&page_size=1"),
        );
        assert_eq!(result["total"], 1, "{term}");
        assert_eq!(result["page"], 1);
        assert_eq!(result["items"][0]["id"], id);
        assert_eq!(result["items"][0]["seq_num"], id);
    }
    let associations = |suffix: &str| {
        get(
            &s,
            &format!("/api/questions/association-candidates?{suffix}"),
        )
    };
    assert_eq!(associations("seq_num=2&exclude_id=2")["total"], 0);
    assert_eq!(associations("q=sample-7")["total"], 0);
    assert_eq!(associations("q=hidden-name&seq_num=1")["total"], 0);
    assert_eq!(associations("seq_num=2")["items"][0]["id"], 2);
    let select = |route: &str, term: &str| {
        let r = s.dispatch(
            "POST",
            &format!("/api/library-transfer/{route}"),
            "application/json",
            json!({"filters":{"search":term}}).to_string().into_bytes(),
            None,
        );
        assert_eq!(r.status, 200);
        serde_json::from_slice::<Value>(&r.body).unwrap()
    };
    for (term, id) in [
        ("sample-7", 2),
        ("图上文字", 1),
        ("hidden-name", 2),
        ("卷_甲 100%", 1),
    ] {
        assert_eq!(select("select-ids", term)["ids"], json!([id]));
        let preview = select("preview", term);
        assert_eq!(preview["total"], 1);
        assert_eq!(preview["items"][0]["id"], id);
    }
    for term in ["#1", "卷_甲 图上文字", "题图 其他"] {
        assert_eq!(select("select-ids", term)["total"], 0);
    }
}

#[test]
fn edit_preserves_omitted_fields_and_rejects_a_stale_editor() {
    let (_lab, root, s) = setup();
    let path = "/api/questions/1";
    let mut original = form("解方程 $x + 3 = 5$");
    original["difficulty"] = "challenge".into();
    original["answer_markdown"] = "$x=2$".into();
    original["source"] = "合成例题".into();
    original["tags"] = "代数".into();
    original["review"] = "验算".into();
    original["category_compulsory"] = "必修一".into();
    original["knowledge_points"] =
        json!([{"code":"1015","role":"auxiliary","status":"suggested","evidence":{"page":2}}]);
    original["sub_knowledge"] =
        json!([{"compulsory":"必修一","chapter":"集合","knowledge":"含义"}]);
    let first = post(&s, &original);
    let token = &first["edit_revision"];
    assert_eq!(token.as_str().unwrap().len(), 64);
    assert_eq!(get(&s, path)["edit_revision"], *token);
    s.request(
        "POST",
        "/api/questions/1/figure_layout",
        &json!({"figure_align":"center","figure_size":"small"}),
        None,
    )
    .unwrap();
    rusqlite::Connection::open(root.database())
        .unwrap()
        .execute(
            "UPDATE questions SET usage_count=2, display_order=33 WHERE id=1",
            [],
        )
        .unwrap();
    assert_eq!(get(&s, path)["edit_revision"], *token);
    let mut patch = json!({"content":"求解 $x + 3 = 5$", "question_type":"detailed_answer",
        "expected_edit_revision":token, "expected_version_code":"A"});
    assert_eq!(
        s.request("POST", "/api/questions", &patch, None)
            .unwrap_err()
            .0,
        422
    );
    let receipt = s.request("PUT", path, &patch, None).unwrap();
    let saved = get(&s, path);
    assert_ne!(saved["edit_revision"], *token);
    assert_eq!(receipt["question"]["edit_revision"], saved["edit_revision"]);
    for key in [
        "difficulty",
        "answer_markdown",
        "source",
        "tags",
        "review",
        "category_compulsory",
        "knowledge_points",
        "sub_knowledge",
    ] {
        assert_eq!(saved[key], first[key], "{key}");
    }
    assert_eq!(saved["figure_size"], "small");
    assert_eq!(saved["figure_align"], "center");
    assert_eq!(saved["figure_align_custom"], true);
    patch["review"] = "".into();
    let err = s.request("PUT", path, &patch, None).unwrap_err();
    assert_eq!(err.0, 409);
    assert_eq!(err.1["code"], "edit_revision_conflict");
    assert_eq!(get(&s, path), saved);
    patch["expected_edit_revision"] = saved["edit_revision"].clone();
    patch["difficulty"] = "".into();
    assert_eq!(s.request("PUT", path, &patch, None).unwrap_err().0, 422);
    patch["difficulty"] = "normal".into();
    patch["knowledge_points"] = json!([]);
    let second = s.request("PUT", path, &patch, None).unwrap();
    assert_eq!(second["question"]["review"], "");
    assert_eq!(second["question"]["knowledge_points"], json!([]));
    assert_eq!(second["question"]["difficulty"], "normal");
    assert_ne!(second["question"]["edit_revision"], saved["edit_revision"]);
    patch["expected_edit_revision"] = second["question"]["edit_revision"].clone();
    rusqlite::Connection::open(root.database())
        .unwrap()
        .execute("UPDATE question_sub_knowledge SET knowledge='修改细分'", [])
        .unwrap();
    assert_eq!(s.request("PUT", path, &patch, None).unwrap_err().0, 409);
}
#[test]
fn edit_revision_protects_unmapped_and_out_of_sync_classification() {
    let (_lab, root, s) = setup();
    let path = "/api/questions/1";
    let mut item = form("合成题目，求函数的定义域。");
    item["category_compulsory"] = "必修一".into();
    item["category_chapter"] = "函数".into();
    post(&s, &item);
    let db = rusqlite::Connection::open(root.database()).unwrap();
    for (unmapped, chapter) in [(false, "人工修订的章节"), (true, "旧库中的章节")] {
        if unmapped {
            db.execute("DELETE FROM question_curriculums WHERE question_id=1", [])
                .unwrap();
        }
        item["expected_edit_revision"] = get(&s, path)["edit_revision"].clone();
        db.execute(
            "UPDATE questions SET category_chapter=? WHERE id=1",
            [chapter],
        )
        .unwrap();
        let error = s.request("PUT", path, &item, None).unwrap_err();
        assert_eq!(error.0, 409);
        assert_eq!(error.1["code"], "edit_revision_conflict");
        assert_eq!(get(&s, path)["category_chapter"], chapter);
    }
}
#[test]
fn sharing_tasks_are_idempotent_across_retries_and_restarts() {
    let (_lab, root, s) = setup();
    let mut q = form("正弦值 $\\sin x$ 为多少？");
    q["source"] = "例%_题".into();
    q["answer_markdown"] = "保密资料".into();
    q["knowledge_points"] = json!([{"code":"1015","status":"suggested"}]);
    post(&s, &q);
    post(&s, &form("已知两个不同的正整数，求其最小公倍数。"));
    let select = |v: Value| {
        let r = s.dispatch(
            "POST",
            "/api/library-transfer/preview",
            "application/json",
            v.to_string().into_bytes(),
            None,
        );
        assert_eq!(r.status, 200);
        serde_json::from_slice::<Value>(&r.body).unwrap()
    };
    let page = select(
        json!({"filters":{"source_keywords":["%_"],"search":"保密资料","knowledge_point_codes":["1015"]}}),
    );
    assert_eq!(page["total"], 1);
    assert!(!page.to_string().contains("保密资料"));
    let page = select(json!({"question_ids":[2,999,1]}));
    assert_eq!(page["missing_ids"], json!([999]));
    assert_eq!(page["items"][0]["id"], 2);
    let archive = s.dispatch(
        "POST",
        "/api/library-transfer/export",
        "application/json",
        br#"{"question_ids":[1]}"#.to_vec(),
        None,
    );
    assert_eq!(archive.status, 200);
    let submit = |s: &Library, id: &str| {
        let mut body=format!("--x\r\nContent-Disposition: form-data; name=\"client_request_id\"\r\n\r\n{id}\r\n--x\r\nContent-Disposition: form-data; name=\"file\"; filename=\"library.zip\"\r\nContent-Type: application/zip\r\n\r\n").into_bytes();
        body.extend_from_slice(&archive.body);
        body.extend_from_slice(b"\r\n--x--\r\n");
        s.dispatch(
            "POST",
            "/api/library-transfer/tasks/import",
            "multipart/form-data; boundary=x",
            body,
            None,
        )
    };
    let check = |s: &Library, id: &str| {
        let path = format!("/api/library-transfer/tasks/{id}");
        for _ in 0..600 {
            let result = s.dispatch("GET", &path, "", vec![], None);
            assert_eq!(result.status, 200);
            let status: Value = serde_json::from_slice(&result.body).unwrap();
            if !matches!(
                status["status"].as_str(),
                Some("running" | "queued" | "committing")
            ) {
                assert!(status.get("digest").is_none());
                return status;
            }
            std::thread::sleep(std::time::Duration::from_millis(20))
        }
        panic!("task did not finish")
    };
    let id = "4d52b36d-73cb-4ca2-b9fe-711c430dbb3f";
    assert_eq!(submit(&s, id).status, 202);
    assert_eq!(submit(&s, id).status, 200);
    let status = check(&s, id);
    assert_eq!(status["status"], "completed", "{status}");
    assert_eq!(status["result"]["imported_count"], 1);
    let backup = &status["result"]["backup"];
    assert!(uuid::Uuid::parse_str(backup.as_str().unwrap()).is_ok());
    let relative = status["result"]["backup_path"].as_str().unwrap();
    assert!(relative.starts_with(".system_generated/automatic-backup-v4/incremental/snapshots/"));
    assert!(root.root().join(relative).is_file());
    assert_eq!(status["result"]["backup_warnings"], json!([]));
    let repeat = "48ff8921-af9f-4674-8c84-2ffb2ef10bce";
    assert_eq!(submit(&s, repeat).status, 202);
    assert_eq!(check(&s, repeat)["status"], "awaiting_confirmation");
    let path = format!("/api/library-transfer/tasks/{repeat}/confirm-import");
    assert_eq!(s.dispatch("POST", &path, "", vec![], None).status, 202);
    let repeated = check(&s, repeat);
    assert_eq!(repeated["status"], "completed");
    assert_eq!(&repeated["result"]["backup"], backup);
    assert_eq!(s.dispatch("POST", &path, "", vec![], None).status, 200);
    let cancel = "306c22ca-4d16-48c1-81c8-91af00aa56a1";
    assert_eq!(submit(&s, cancel).status, 202);
    assert_eq!(check(&s, cancel)["status"], "awaiting_confirmation");
    let path = format!("/api/library-transfer/tasks/{cancel}/confirm-import");
    assert_eq!(s.dispatch("DELETE", &path, "", vec![], None).status, 204);
    assert!(!root
        .state()
        .join("native-transfer")
        .join(cancel)
        .join("library.zip")
        .exists());
    let uncertain = "7aedabd7-eb8f-4244-94bb-a4bf2c8e6187";
    let dir = root.state().join("native-transfer").join(uncertain);
    fs::create_dir(&dir).unwrap();
    fs::write(
        dir.join("state.json"),
        json!({"task_id":uncertain,"operation":"import","status":"running","stage":"writing",
            "result":{"backup":backup,"backup_path":relative,
                "backup_warnings":[{"message":"合成缺图提示","missing_upload_count":1}]}})
        .to_string(),
    )
    .unwrap();
    drop(s);
    let s = Library::open_lab(root).unwrap();
    let interrupted = check(&s, uncertain);
    assert_eq!(interrupted["status"], "unknown");
    assert_eq!(&interrupted["result"]["backup"], backup);
    assert_eq!(interrupted["result"]["backup_path"], relative);
    assert_eq!(
        interrupted["result"]["backup_warnings"][0]["missing_upload_count"],
        1
    );
    assert_eq!(submit(&s, id).status, 200);
    assert_eq!(get(&s, "/api/stats")["total_count"], 4);

    // A synthetic ordering overflow fails inside the write transaction,
    // after the checkpoint has been verified and recorded on disk.
    let (_other_lab, other_root, other) = setup();
    post(&other, &form("只保留原题"));
    drop(other);
    let db = rusqlite::Connection::open(other_root.database()).unwrap();
    db.execute(
        "UPDATE questions SET display_order=?,content='![](/static/uploads/absent.gif)'",
        [i64::MAX],
    )
    .unwrap();
    drop(db);
    let other = Library::open_lab(other_root.clone()).unwrap();
    assert_eq!(submit(&other, id).status, 202);
    let failed = check(&other, id);
    assert_eq!(failed["status"], "failed", "{failed}");
    assert_eq!(failed["error"]["backup"], failed["result"]["backup"]);
    assert_eq!(
        failed["error"]["backup_warnings"][0]["missing_upload_count"],
        1
    );
    assert!(other_root
        .root()
        .join(failed["result"]["backup_path"].as_str().unwrap())
        .is_file());
    assert_eq!(get(&other, "/api/stats")["total_count"], 1);
    drop(other);
    let other = Library::open_lab(other_root).unwrap();
    assert_eq!(submit(&other, id).status, 200);
    assert_eq!(check(&other, id), failed);
    assert_eq!(get(&other, "/api/stats")["total_count"], 1);
}

#[test]
fn precheck_write_and_stored_evidence_agree_after_promoting_images() {
    for mode in ["embedded", "repeated", "structured", "shared"] {
        let (_lab, root, s) = setup();
        let assets = mathbank_assets::Assets::from(&root);
        let dir = assets.uploads.join("tmp");
        fs::create_dir_all(&dir).unwrap();
        for (i, name) in ["prompt", "answer", "review", "reference"]
            .iter()
            .enumerate()
        {
            let pic =
                image::RgbaImage::from_pixel(16, 16, image::Rgba([(i * 50) as u8, 120, 55, 255]));
            pic.save(dir.join(format!("{name}.png"))).unwrap();
        }
        let prompt = "/static/uploads/tmp/prompt.png";
        let answer = "/static/uploads/tmp/answer.png";
        let review = "/static/uploads/tmp/review.png";
        let reference = "/static/uploads/tmp/reference.png";
        let mut item = form(&format!("求面积 ![题图]({prompt})"));
        item["answer_markdown"] = format!("解答 ![]({answer})").into();
        item["review"] = format!("评析 ![]({review})").into();
        if mode == "repeated" {
            item["image_paths"] = json!([prompt, prompt.trim_start_matches('/'), answer, answer]);
        }
        if matches!(mode, "shared" | "structured") {
            let code = r"\begin{tikzpicture}\draw (0,0)--(1,1);\end{tikzpicture}";
            item["content_tikz_assets"] = json!([{"id":"p","tikz_code":code,"image_path":prompt,"reference_image_path":reference}]);
            item["answer_tikz_assets"] = json!([{"id":"a","tikz_code":code,"image_path":answer}]);
            if mode == "shared" {
                item["answer_markdown"] =
                    format!("同图 ![]({})", prompt.trim_start_matches('/')).into();
            }
        }
        let check = |q: &Value| {
            s.request(
                "POST",
                "/api/questions/check-duplicates",
                &json!({"items":[q]}),
                None,
            )
            .unwrap()["items"][0]
                .clone()
        };
        let hash = check(&item)["snapshot_hash"].clone();
        item["duplicate_snapshot_hash"] = hash.clone();
        let result = s.request("POST", "/api/questions", &item, None).unwrap();
        let saved = &result["question"];
        let map = &result["asset_path_map"];
        assert_eq!(
            saved["image_paths"],
            json!([map[prompt], map[answer]]),
            "{mode}"
        );
        assert!(!saved["answer_markdown"].as_str().unwrap().contains("/tmp/"));
        let needle = check(saved);
        assert_eq!(needle["snapshot_hash"], hash, "{mode}");
        assert_eq!(needle["candidates"][0]["snapshot_hash"], hash, "{mode}");
        let db = ReadOnlyDatabase::open(root.database()).unwrap();
        let (stored,visible):(String,String)=db.connection().query_row(
            "SELECT content_revision_hash,visible_image_hashes FROM question_fingerprints WHERE question_id=1",
            [],|r|Ok((r.get(0)?,r.get(1)?))).unwrap();
        assert_eq!(hash, stored);
        let signature = mathbank_assets::reader::signature(&assets, prompt, 4096)
            .unwrap()
            .1;
        assert_eq!(
            serde_json::from_str::<Value>(&visible).unwrap(),
            json!([signature])
        );
        // Keep the text and location identical. Only the decoded answer
        // pixels change, which must invalidate the preflight snapshot.
        image::RgbaImage::from_pixel(16, 16, image::Rgba([255u8, 0, 120, 255]))
            .save(dir.join("answer.png"))
            .unwrap();
        let changed = check(&item);
        assert_ne!(changed["snapshot_hash"], hash, "{mode}");
        assert!(changed["candidates"][0]["reasons"]
            .as_array()
            .unwrap()
            .contains(&json!("ANSWER_DIFF")));
        let error = s
            .request("PUT", "/api/questions/1", &item, None)
            .unwrap_err();
        assert_eq!(error.1["code"], "duplicate_snapshot_stale");
        item["duplicate_snapshot_hash"] = changed["snapshot_hash"].clone();
        let conflict = s
            .request("POST", "/api/questions", &item, None)
            .unwrap_err();
        assert_eq!(conflict.1["code"], "duplicate_review_required");
        assert_eq!(conflict.1["candidates"], changed["candidates"]);
        assert_eq!(
            get(&s, "/api/questions/1")["answer_markdown"],
            saved["answer_markdown"]
        );
    }
}

#[test]
fn committed_edits_keep_shared_images_until_the_last_reference_is_removed() {
    use base64::Engine;
    let (_lab, root, s) = setup();
    let a = mathbank_assets::Assets::from(&root);
    fs::create_dir_all(&a.uploads).unwrap();
    let bytes=base64::engine::general_purpose::STANDARD.decode(
        "iVBORw0KGgoAAAANSUhEUgAAAA0AAAANCAIAAAD9iXMrAAAAGklEQVR4nGNkYPjPQARgIkYRw6g6XGCwhx8AH4kBGS0V4qgAAAAASUVORK5CYII=").unwrap();
    let path = a.uploads.join("shared.png");
    let url = "/static/uploads/shared.png";
    fs::write(&path, &bytes).unwrap();
    let mut first = form("已知直角三角形的两条直角边，求面积。");
    first["image_paths"] = json!([url]);
    post(&s, &first);
    let mut second = form("集合 A 和集合 B 的交集等于什么？");
    second["review"] = format!("图解 ![集合]({url})").into();
    post(&s, &second);
    s.request("PUT", "/api/questions/1", &form("新的题目内容"), None)
        .unwrap();
    assert!(path.exists());
    let impact = get(&s, "/api/questions/2/delete-impact");
    s.request(
        "DELETE",
        "/api/questions/2",
        &Value::Null,
        impact["revision"].as_str(),
    )
    .unwrap();
    assert!(!path.exists());
    assert!(a.retained.join("files/shared.png").is_file());
    let response = s.dispatch("GET", url, "", vec![], None);
    assert_eq!(response.status, 200);
    assert_eq!(response.body, bytes);
    assert!(path.exists());
}

#[test]
fn startup_retention_skips_young_files_and_fails_closed_on_damaged_projects() {
    use std::time::{Duration, SystemTime};
    let (_lab, root, s) = setup();
    let a = mathbank_assets::Assets::from(&root);
    fs::create_dir_all(a.uploads.join("tmp")).unwrap();
    for (name, age) in [
        ("tmp/test.png", 605),
        ("recent.png", 605),
        ("old.png", 3605),
    ] {
        let f = fs::File::create(a.uploads.join(name)).unwrap();
        f.set_modified(SystemTime::now() - Duration::from_secs(age))
            .unwrap();
    }
    let dir = mathbank_document::DocumentPaths::from(&root).projects;
    fs::create_dir_all(dir.join(".trash")).unwrap();
    let trash = dir.join(".trash/pending");
    fs::write(&trash, b"unconfirmed").unwrap();
    assert!(s.retain_orphans().is_err());
    assert!(a.uploads.join("tmp/test.png").exists());
    fs::remove_file(trash).unwrap();
    assert_eq!(s.retain_orphans().unwrap(), 2);
    assert!(a.uploads.join("recent.png").is_file());
    assert!(a.retained.join("files/tmp/test.png").is_file());
    assert!(a.retained.join("files/old.png").is_file());
}

#[test]
fn switching_preserves_history_and_rejects_stale_edits() {
    let (_temp, root, s) = setup();
    let a = get(&s, "/api/config/metadata");
    let mut item = form("求集合 $A$");
    item["category_compulsory"] = "必修一".into();
    item["category_chapter"] = "原有自定义章节".into();
    item["knowledge_points"] = json!([{"code":"1015","status":"confirmed"}]);
    post(&s, &item);
    let b = get(&s, "/api/config/curriculum-presets/B")["metadata"].clone();
    let reply = s.request("POST", "/api/config/metadata", &b, None).unwrap();
    assert_eq!(reply["classification_switch"]["created"], 1);
    assert_eq!(
        s.request("PUT", "/api/questions/1", &item, None)
            .unwrap_err()
            .0,
        409
    );
    assert_ne!(
        get(&s, "/api/questions/1")["category_chapter"],
        "原有自定义章节"
    );
    drop(s);
    let s = Library::open_lab(root).unwrap();
    assert_eq!(get(&s, "/api/config/metadata"), b);
    let reply = s.request("POST", "/api/config/metadata", &a, None).unwrap();
    assert_eq!(reply["classification_switch"]["restored_existing"], 1);
    assert_eq!(
        get(&s, "/api/questions/1")["category_chapter"],
        "原有自定义章节"
    );
}

#[test]
fn interrupted_writer_never_publishes_partial_records() {
    if let Some(path) = std::env::var_os("MATHBANK_P5_INTERRUPTION_LAB") {
        let project = Project::open(std::path::Path::new(&path)).unwrap();
        let writer = mathbank_storage::writer::Writer::open_lab(&project).unwrap();
        writer.write::<(),mathbank_storage::writer::Failure>(|tx|{
            tx.execute("INSERT INTO questions(content) VALUES('interrupted')",[])?;
            tx.execute("INSERT INTO question_curriculums(question_id,version_code) VALUES(last_insert_rowid(),'A')",[])?;
            std::process::exit(77)
        }).unwrap();
    }
    let (_temp, root, s) = setup();
    post(&s, &form("committed"));
    drop(s);
    let proc = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "interrupted_writer_never_publishes_partial_records",
        ])
        .env("MATHBANK_P5_INTERRUPTION_LAB", root.root())
        .status()
        .unwrap();
    assert_eq!(proc.code(), Some(77));
    let s = Library::open_lab(root.clone()).unwrap();
    assert_eq!(get(&s, "/api/stats")["total_count"], 1);
    assert_eq!(get(&s, "/api/questions/1")["content"], "committed");
    schema::audit(
        ReadOnlyDatabase::open(root.database())
            .unwrap()
            .connection(),
    )
    .unwrap();
}
#[test]
fn rollback_preserves_evidence_images_and_usage() {
    let (_lab, root, s) = setup();
    let mut q = form("求解 $x=1$");
    q["knowledge_points"] = json!([{"code":"1015","role":"auxiliary","status":"suggested","evidence":{"page":2},"origin":"试卷"}]);
    q["sub_knowledge"] = json!([{"compulsory":"必修一","chapter":"集合","knowledge":"含义"}]);
    assert_eq!(post(&s, &q)["id"], 1);
    let initial = get(&s, "/api/questions/1");
    assert_eq!(
        initial["knowledge_points"][0]["evidence"]["page"], 2,
        "{initial}"
    );
    let mut changed = form("内容已改变");
    changed["knowledge_points"] = json!([{"code":"1015"},{"code":"invalid"}]);
    assert_eq!(
        s.request("PUT", "/api/questions/1", &changed, None)
            .unwrap_err()
            .0,
        400
    );
    changed["knowledge_points"] = json!([]);
    changed["image_paths"] = json!(["/static/uploads/missing.png"]);
    assert_eq!(
        s.request("PUT", "/api/questions/1", &changed, None)
            .unwrap_err()
            .0,
        400
    );
    let bad = json!({"questions":[{"id":1},{"id":8888}]});
    assert_eq!(
        s.request("POST", "/api/paper/save", &bad, None)
            .unwrap_err()
            .0,
        400
    );
    assert_eq!(get(&s, "/api/questions/1"), initial);
    assert_eq!(get(&s, "/api/papers")["data"], json!([]));
    s.request("PUT", "/api/questions/1", &form("编辑后"), None)
        .unwrap();
    assert_eq!(
        get(&s, "/api/questions/1")["knowledge_points"],
        initial["knowledge_points"]
    );
    assert_eq!(
        get(&s, "/api/questions/1")["sub_knowledge"],
        initial["sub_knowledge"]
    );
    schema::audit(
        ReadOnlyDatabase::open(root.database())
            .unwrap()
            .connection(),
    )
    .unwrap();
}

#[test]
fn references_and_delete_revision() {
    let (_lab, root, s) = setup();
    let mut a = form("A");
    a["source"] = "测试书 | 例 2.6".into();
    let mut b = form("见例2.6及2.7，`例2.8` 和 $例2.9$");
    b["source"] = "测试书 | 例2.5".into();
    post(&s, &b);
    post(&s, &a);
    let before = get(&s, "/api/questions/2/delete-impact");
    assert_eq!(before["reference_count"], 1);
    let p = json!({"paper_type":"exam_19","questions":[{"id":1,"score":3},{"id":2,"score":9,"solution_space_lines":2}]});
    s.request("POST", "/api/paper/save", &p, None).unwrap();
    assert_eq!(
        get(&s, "/api/papers/1")["data"]["questions"][1]["solution_space_lines"],
        2
    );
    assert_eq!(
        s.request(
            "DELETE",
            "/api/questions/2",
            &Value::Null,
            before["revision"].as_str()
        )
        .unwrap_err()
        .0,
        409
    );
    let after = get(&s, "/api/questions/2/delete-impact");
    assert_eq!(after["papers"][0]["questions"][0]["number"], 16);
    s.request(
        "DELETE",
        "/api/questions/2",
        &Value::Null,
        after["revision"].as_str(),
    )
    .unwrap();
    assert_eq!(get(&s, "/api/papers")["data"][0]["total_score"], 3);
    post(&s, &a);
    let refs = get(&s, "/api/questions/1")["question_references"].clone();
    assert_eq!(refs.as_array().unwrap().len(), 2, "{refs}");
    assert!(refs[0]["target_question_id"].is_null(), "{refs}");
    s.request("DELETE", "/api/papers/1", &Value::Null, None)
        .unwrap();
    assert_eq!(get(&s, "/api/questions/1")["usage_count"], 0);
    schema::audit(
        ReadOnlyDatabase::open(root.database())
            .unwrap()
            .connection(),
    )
    .unwrap();
}

#[test]
fn duplicate_limits_reject_ambiguous_ids_and_count_only_ready_fingerprints() {
    let (_lab, root, s) = setup();
    let question = form("查重边界样题");
    post(&s, &question);
    post(&s, &question);
    let check = |limit: Value, exclude: Value| {
        s.request("POST", "/api/questions/check-duplicates", &json!({
            "items":[{"content":question["content"],"question_type":question["question_type"],"exclude_id":exclude}],
            "max_candidates":limit,
        }), None)
    };
    for v in [
        json!("不是数字"),
        json!([4]),
        json!(true),
        json!(false),
        json!(1.9),
        json!("+1"),
        json!("00000000000000000001"),
    ] {
        assert_eq!(check(v.clone(), Value::Null).unwrap_err().0, 400);
        assert_eq!(check(json!(1), v).unwrap_err().0, 400);
    }
    assert_eq!(check(json!(1), json!(1u64 << 63)).unwrap_err().0, 400);
    assert_eq!(
        check(json!(0), Value::Null).unwrap()["items"][0]["candidates"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let item = check(json!(""), json!(" 1 ")).unwrap();
    assert_eq!(item["items"][0]["candidates"][0]["id"], 2);
    assert_eq!(item["items"][0]["candidates"][0]["seq_num"], 2);
    assert_eq!(item["index"]["ready"], true);
    rusqlite::Connection::open(root.database())
        .unwrap()
        .execute(
            "UPDATE question_fingerprints SET status='pending' WHERE question_id=2",
            [],
        )
        .unwrap();
    let item = check(json!("5"), json!(1)).unwrap();
    assert_eq!(item["index"]["ready"], false);
    assert_eq!(item["index"]["indexed"], 1);
    assert_eq!(item["items"][0]["candidates"], json!([]));
}

#[test]
fn contention_and_fresh_duplicate_review() {
    let (_lab, root, s) = setup();
    assert!(Library::open_lab(root.clone()).is_err());
    let mut v = form("试题甲 $x=1$");
    v["duplicate_snapshot_hash"] =
        mathbank_search::fingerprint(&serde_json::from_value(v.clone()).unwrap())
            .content_revision_hash
            .into();
    let s = Arc::new(s);
    let mut threads = vec![];
    for _ in 0..8 {
        let (s, item) = (s.clone(), v.clone());
        threads.push(std::thread::spawn(move || {
            s.request("POST", "/api/questions", &item, None)
        }));
    }
    let results: Vec<_> = threads.into_iter().map(|t| t.join().unwrap()).collect();
    assert_eq!(
        results.iter().filter(|r| r.is_ok()).count(),
        1,
        "{results:?}"
    );
    for problem in results.into_iter().filter_map(Result::err) {
        assert_eq!(problem.0, 409);
        assert_eq!(problem.1["code"], "duplicate_review_required");
        assert_eq!(problem.1["candidates"][0]["id"], 1);
        assert_eq!(problem.1["candidates"][0]["requires_human_review"], true);
        assert_eq!(
            problem.1["candidates"][0]["snapshot_hash"],
            v["duplicate_snapshot_hash"]
        );
    }
    v["duplicate_override"] = "independent".into();
    assert_eq!(post(&s, &v)["id"], 2);
    v["content"] = "试题乙".into();
    assert_eq!(
        s.request("POST", "/api/questions", &v, None).unwrap_err().1["code"],
        "duplicate_snapshot_stale"
    );
    drop(s);
    let reopened = Library::open_lab(root.clone()).unwrap();
    assert_eq!(get(&reopened, "/api/questions?page=1")["total"], 2);
    schema::audit(
        ReadOnlyDatabase::open(root.database())
            .unwrap()
            .connection(),
    )
    .unwrap();
}

#[test]
fn v4_saved_paper_keeps_edits_separate_from_bank_and_other_papers() {
    let (_lab, _root, s) = setup();
    post(&s, &form("BANK ORIGINAL"));
    let edited = json!({"title":"Edited","answer_mode":"answers_only","questions":[
        {"id":1,"content_override":"PAPER EDIT","solution_space_lines":4,"page_break_after":true}]});
    s.request("POST", "/api/paper/save", &edited, None).unwrap();
    let row = get(&s, "/api/papers/1")["data"].clone();
    assert_eq!(row["answer_mode"], "answers_only");
    assert_eq!(row["questions"][0]["page_break_after"], true);
    let invalid = json!({"questions":[{"id":1,"page_break_after":"false"}]});
    assert!(s
        .request("POST", "/api/paper/save", &invalid, None)
        .is_err());
    assert_eq!(row["questions"][0]["solution_space_lines"], 4);
    assert_eq!(row["questions"][0]["content_override"], "PAPER EDIT");
    assert_eq!(row["questions"][0]["question"]["content"], "BANK ORIGINAL");
    let other = json!({"title":"Other","questions":[{"id":1}]});
    s.request("POST", "/api/paper/save", &other, None).unwrap();
    assert!(get(&s, "/api/papers/2")["data"]["questions"][0]["content_override"].is_null());
    assert_eq!(get(&s, "/api/questions/1")["content"], "BANK ORIGINAL");
    for bad in [
        json!({"questions":[{"id":1,"content_override":false}]}),
        json!({"answer_mode":"invalid","questions":[{"id":1}]}),
    ] {
        assert!(s.request("POST", "/api/paper/save", &bad, None).is_err());
    }
    assert_eq!(get(&s, "/api/papers")["data"].as_array().unwrap().len(), 2);
}
