use super::*;
use chrono::Duration;
use mathbank_storage::native_library;
use std::path::PathBuf;

fn fixture() -> (tempfile::TempDir, Project, DateTime<Utc>) {
    let dir = tempfile::tempdir().unwrap();
    let project = native_library::create(&dir.path().join("synthetic")).unwrap();
    drop(Writer::open_native(&project).unwrap());
    (
        dir,
        project,
        DateTime::from_timestamp(1_800_000_000, 0).unwrap(),
    )
}

fn store(project: &Project) -> PathBuf {
    project.state().join(STORE_NAME)
}

fn add_question(writer: &Writer, content: &str) {
    writer
        .write::<_, mathbank_storage::writer::Failure>(|c| {
            c.execute("INSERT INTO questions(content) VALUES(?)", [content])?;
            Ok(())
        })
        .unwrap();
}

fn read(path: &Path) -> Value {
    serde_json::from_slice(&files::read(path, 4 << 20).unwrap()).unwrap()
}

#[test]
fn shared_daily_survives_restart_promotes_original_and_preserves_manual_references() {
    let (_lab, project, base) = fixture();
    let root = store(&project);
    let repo = root.join("incremental");
    let writer = Writer::open_native(&project).unwrap();
    assert!(tick(&project).is_err());
    let first = run(&project, base, true).unwrap();
    assert_eq!(first["created"].as_array().unwrap().len(), 1);
    let first_path = project.root().join(first["backup_path"].as_str().unwrap());
    let original = read(&first_path);
    assert_eq!(original["version"], 3);
    assert!(original["database"]["page"]
        .as_u64()
        .unwrap()
        .is_power_of_two());
    add_question(&writer, "added after first recovery point");
    drop(writer);
    let second = run(&project, base, false).unwrap();
    assert_eq!(second["reused_snapshot"], true);
    assert_eq!(second["backup"], first["backup"]);
    let manual = project.state().join("manual.zip");
    incremental::materialize(&repo, first["backup"].as_str().unwrap(), &manual).unwrap();
    let manual_id = incremental::publish(&repo, &manual).unwrap();
    let unmanaged = root.join("full").join("manual.zip");
    files::atomic(&unmanaged, b"mine", false).unwrap();
    let unclaimed = repo.join("objects").join("a".repeat(64));
    files::atomic(&unclaimed, b"untouched", false).unwrap();
    let day = run(&project, base + Duration::days(1), false).unwrap();
    let next = read(&project.root().join(day["backup_path"].as_str().unwrap()));
    assert_ne!(original["blocks"], next["blocks"]);
    let later = run(&project, base + Duration::days(7), false).unwrap();
    assert_eq!(later["created"].as_array().unwrap().len(), 2);
    assert_eq!(later["deletions"], 1);
    assert!(!first_path.exists());
    let weekly = &later["created"][1];
    assert_eq!(weekly["kind"], "full");
    assert_eq!(weekly["published"], first["created"][0]["published"]);
    let zip = root
        .join("full")
        .join(format!("{}.zip", weekly["id"].as_str().unwrap()));
    assert_eq!(fs::read(&zip).unwrap(), fs::read(&manual).unwrap());
    assert_eq!(full::verify(&zip).unwrap()["row_counts"]["questions"], 0);
    let restored = project.state().join("manual-restored.zip");
    incremental::materialize(&repo, &manual_id.to_string(), &restored).unwrap();
    assert_eq!(fs::read(&restored).unwrap(), fs::read(&manual).unwrap());
    assert_eq!(files::read(&unmanaged, 10).unwrap(), b"mine");
    assert_eq!(files::read(&unclaimed, 12).unwrap(), b"untouched");
}

#[test]
fn rotation_reclaims_only_exclusive_objects_and_keeps_current_reconstructible() {
    let (_lab, project, base) = fixture();
    let writer = Writer::open_native(&project).unwrap();
    for i in 0..=42 {
        add_question(&writer, &format!("Question {i}"));
        let result = run(&project, base + Duration::days(i), false).unwrap();
        if i == 7 {
            assert!(result["deleted_objects"].as_u64().unwrap() > 0);
        }
        let active = read(&store(&project).join("index.json"));
        assert!(active["records"].as_array().unwrap().len() <= 10, "day {i}");
    }
    let root = store(&project);
    let index = read(&root.join("index.json"));
    let records = index["records"].as_array().unwrap();
    assert_eq!(records.iter().filter(|r| r["kind"] == "full").count(), 3);
    assert_eq!(records.len(), 10);
    let mut daily = vec![];
    let mut weekly = vec![];
    for (i, entry) in records.iter().enumerate() {
        let day = (serde_json::from_value::<DateTime<Utc>>(entry["published"].clone()).unwrap()
            - base)
            .num_days();
        let output = if entry["kind"] == "incremental" {
            daily.push(day);
            let output = project.state().join(format!("recovery-{i}.zip"));
            incremental::materialize(
                &root.join("incremental"),
                entry["id"].as_str().unwrap(),
                &output,
            )
            .unwrap();
            output
        } else {
            weekly.push(day);
            root.join("full")
                .join(format!("{}.zip", entry["id"].as_str().unwrap()))
        };
        let proof = full::verify(&output).unwrap();
        assert_eq!(proof["assets_complete"], true);
        assert_eq!(proof["row_counts"]["questions"], day + 1);
    }
    assert_eq!(daily, [36, 37, 38, 39, 40, 41, 42]);
    assert_eq!(weekly, [21, 28, 35]);
}

#[test]
fn same_size_corruption_in_an_older_survivor_prevents_retirement_and_retry_reuses_today() {
    let (_lab, project, base) = fixture();
    let writer = Writer::open_native(&project).unwrap();
    let first = run(&project, base, false).unwrap();
    add_question(&writer, "keep");
    let second = run(&project, base + Duration::days(1), false).unwrap();
    add_question(&writer, "today");
    let now = base + Duration::days(7);
    let today = run(&project, now, true).unwrap();
    let path = |point: &Value| project.root().join(point["backup_path"].as_str().unwrap());
    let old = read(&path(&first));
    let kept = read(&path(&second));
    let latest = read(&path(&today));
    let unique = kept["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|block| {
            !old["blocks"].as_array().unwrap().contains(block)
                && !latest["blocks"].as_array().unwrap().contains(block)
        })
        .unwrap();
    let object = store(&project)
        .join("incremental/objects")
        .join(unique.as_str().unwrap());
    let original = fs::read(&object).unwrap();
    let mut damaged = original.clone();
    damaged[0] ^= 1;
    files::atomic(&object, &damaged, true).unwrap();
    assert!(run(&project, now, false).is_err());
    assert!(path(&first).exists() && path(&second).exists() && path(&today).exists());
    assert_eq!(fs::read(&object).unwrap(), damaged);
    files::atomic(&object, &original, true).unwrap();
    let retry = run(&project, now, false).unwrap();
    assert_eq!(retry["backup"], today["backup"]);
    assert_eq!(retry["reused_snapshot"], true);
    assert!(!path(&first).exists() && path(&second).exists() && path(&today).exists());
}

#[test]
fn reject_missing_index_future_time_changed_store_and_locked_repository() {
    let (_lab, project, base) = fixture();
    let first = run(&project, base, false).unwrap();
    let root = store(&project);
    let path = root.join("index.json");
    let bytes = fs::read(&path).unwrap();
    assert!(run(&project, base - Duration::seconds(1), false).is_err());
    let guard = incremental::Repository::open(&root.join("incremental"), false, false).unwrap();
    assert!(run(&project, base, true).is_err());
    drop(guard);
    fs::remove_file(&path).unwrap();
    assert!(run(&project, base, false).is_err());
    assert!(!path.exists());
    files::atomic(&path, b"{broken", false).unwrap();
    assert!(run(&project, base, false).is_err());
    files::atomic(&path, &bytes, true).unwrap();
    fs::rename(root.join("full"), root.join("moved")).unwrap();
    fs::create_dir(root.join("full")).unwrap();
    assert!(run(&project, base, true).is_err());
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert!(project
        .root()
        .join(first["backup_path"].as_str().unwrap())
        .is_file());
}

#[test]
fn damage_never_authorizes_reuse_or_pruning() {
    let (_lab, project, base) = fixture();
    let first = run(&project, base, false).unwrap();
    let snapshot = project.root().join(first["backup_path"].as_str().unwrap());
    let manifest = read(&snapshot);
    let catalog = store(&project)
        .join("incremental/objects")
        .join(manifest["blocks"][1].as_str().unwrap());
    let bytes = fs::read(&catalog).unwrap();
    let page = catalog
        .parent()
        .unwrap()
        .join(std::str::from_utf8(&bytes[..64]).unwrap());
    files::atomic(&page, b"corrupt", true).unwrap();
    assert!(run(&project, base, true).is_err());
    assert!(run(&project, base + Duration::days(8), false).is_err());
    assert_eq!(fs::read(&page).unwrap(), b"corrupt");
    assert!(snapshot.exists() && catalog.exists());
}

#[test]
fn incomplete_receipt_is_never_used_for_a_strict_capture() {
    let (_lab, project, base) = fixture();
    let writer = Writer::open_native(&project).unwrap();
    add_question(&writer, "![synthetic](/static/uploads/lost.png)");
    let receipt = run(&project, base, true).unwrap();
    assert_eq!(receipt["backup_warnings"][0]["missing_upload_count"], 1);
    assert_eq!(
        run(&project, base, true).unwrap()["backup"],
        receipt["backup"]
    );
    assert!(matches!(run(&project, base, false), Err(Failure::Missing)));
    let assets = mathbank_assets::Assets::from(&project);
    let path = assets.retained.join("files");
    files::descend(project.root(), &path, true).unwrap();
    files::atomic(&path.join("lost.png"), b"orphan", false).unwrap();
    assert!(run(&project, base + Duration::days(1), true).is_err());
    assert_eq!(fs::read(path.join("lost.png")).unwrap(), b"orphan");
}

#[test]
fn interrupted_retirement_rechecks_live_manifests_and_resumes() {
    let (_lab, project, base) = fixture();
    let first = run(&project, base, false).unwrap();
    let writer = Writer::open_native(&project).unwrap();
    add_question(&writer, "later");
    let now = base + Duration::days(31);
    let latest = run(&project, now, true).unwrap();
    let mut s = Store::open(&project, now).unwrap();
    let old = &s.index.records[0];
    let manifest = read(&s.root.join(old.relative_path()));
    let tail = manifest["blocks"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .as_str()
        .unwrap();
    let lost = s.root.join("incremental/objects").join(tail);
    s.prepare_retirement(&[0]).unwrap();
    s.save().unwrap();
    drop(s);
    // Simulate a stopped collector after unlinking one retired private block.
    fs::remove_file(lost).unwrap();
    let result = run(&project, now, false).unwrap();
    assert_eq!(result["deletions"], 1);
    assert!(!project
        .root()
        .join(first["backup_path"].as_str().unwrap())
        .exists());
    assert_eq!(result["backup"], latest["backup"]);
    assert_eq!(
        read(&store(&project).join("index.json"))["retiring"],
        json!([])
    );
    assert_eq!(run(&project, now, false).unwrap()["deletions"], 0);
}

// A synthetic 1x1 GIF. Backups must preserve the complete original bytes.
const PIXEL: &[u8] =
    b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xff\xff\xff,\0\0\0\0\x01\0\x01\0\0\x02\x02D\x01\0;";

#[test]
fn complete_point_wins_when_a_missing_figure_returns_at_the_same_time() {
    let (_lab, project, base) = fixture();
    let writer = Writer::open_native(&project).unwrap();
    add_question(&writer, "![x](/static/uploads/b.gif)");
    let partial = run(&project, base, true).unwrap();
    let assets = mathbank_assets::Assets::from(&project);
    files::descend(project.root(), &assets.uploads, true).unwrap();
    files::atomic(&assets.uploads.join("b.gif"), PIXEL, false).unwrap();
    let strict = run(&project, base, false).unwrap();
    assert_ne!(partial["backup"], strict["backup"]);
    assert_eq!(strict["deletions"], 1);
    let again = run(&project, base, true).unwrap();
    assert_eq!(again["backup"], strict["backup"]);
    assert_eq!(again["backup_warnings"], json!([]));
}

#[test]
fn earlier_figure_does_not_shift_existing_members() {
    let (_lab, project, base) = fixture();
    let writer = Writer::open_native(&project).unwrap();
    let assets = mathbank_assets::Assets::from(&project);
    files::descend(project.root(), &assets.uploads, true).unwrap();
    let capture = |name: &str, days: i64| {
        files::atomic(&assets.uploads.join(name), PIXEL, false).unwrap();
        add_question(&writer, &format!("![image](/static/uploads/{name})"));
        let result = run(&project, base + Duration::days(days), false).unwrap();
        let snapshot = read(&project.root().join(result["backup_path"].as_str().unwrap()));
        let zip = project.state().join(format!("day-{days}.zip"));
        let repo = store(&project).join("incremental");
        incremental::materialize(&repo, result["backup"].as_str().unwrap(), &zip).unwrap();
        let mut archive = full::archive(&zip).unwrap();
        let file = archive.by_name("uploads/z.gif").unwrap();
        let raw = fs::read(&zip).unwrap();
        let bytes = &raw
            [file.header_start() as usize..(file.data_start() + file.compressed_size()) as usize];
        let digest = format!("{:x}", <sha2::Sha256 as sha2::Digest>::digest(bytes));
        assert!(snapshot["blocks"]
            .as_array()
            .unwrap()
            .contains(&json!(digest)));
        assert_eq!(fs::read(repo.join("objects").join(&digest)).unwrap(), bytes);
        digest
    };
    let original = capture("z.gif", 0);
    assert_eq!(capture("a.gif", 1), original);
    assert_eq!(capture("c.gif", 7), original);
}

#[test]
fn large_member_catalog_shares_shards_and_stops_rotation_on_damage() {
    let (_lab, project, base) = fixture();
    let writer = Writer::open_native(&project).unwrap();
    let uploads = mathbank_assets::Assets::from(&project).uploads;
    files::descend(project.root(), &uploads, true).unwrap();
    let mut content = String::new();
    for i in 0..320 {
        let name = format!("z{i:03}.gif");
        fs::write(uploads.join(&name), PIXEL).unwrap();
        content.push_str(&format!("![x](/static/uploads/{name})\n"));
    }
    add_question(&writer, &content);
    let root = store(&project);
    let repo = root.join("incremental");
    let first = run(&project, base, false).unwrap();
    let original = project.state().join("before.zip");
    incremental::materialize(&repo, first["backup"].as_str().unwrap(), &original).unwrap();
    let manifest = read(&project.root().join(first["backup_path"].as_str().unwrap()));
    let shards = manifest["shards"].as_array().unwrap();
    assert!(shards.len() >= 2 && manifest.get("tail").is_none());
    fs::write(uploads.join("a.gif"), PIXEL).unwrap();
    add_question(&writer, "![x](/static/uploads/a.gif)");
    let second = run(&project, base + Duration::days(1), false).unwrap();
    let updated = read(&project.root().join(second["backup_path"].as_str().unwrap()));
    let current = updated["shards"].as_array().unwrap();
    let shared = shards
        .iter()
        .find(|s| current.contains(s))
        .expect("stable member shard");
    let now = base + Duration::days(7);
    let later = run(&project, now, false).unwrap();
    let weekly = root.join("full").join(format!(
        "{}.zip",
        later["created"][1]["id"].as_str().unwrap()
    ));
    assert_eq!(fs::read(&weekly).unwrap(), fs::read(&original).unwrap());
    let restored = project.state().join("new.zip");
    incremental::materialize(&repo, second["backup"].as_str().unwrap(), &restored).unwrap();
    assert_eq!(full::verify(&restored).unwrap()["upload_file_count"], 321);
    let path = repo.join("objects").join(shared["key"].as_str().unwrap());
    files::atomic(&path, b"broken", true).unwrap();
    assert!(run(&project, now, false).is_err());
    assert!(run(&project, now + Duration::days(31), false).is_err());
    assert_eq!(fs::read(path).unwrap(), b"broken");
    assert!(weekly.exists());
}

#[test]
fn legacy_index_checks_every_archive_before_upgrade_and_reuses_the_day() {
    let (_lab, project, base) = fixture();
    let root = store(&project);
    let repo = root.join("incremental");
    let objects = repo.join("objects");
    let snapshots = repo.join("snapshots");
    for path in [&root.join("full"), &objects, &snapshots] {
        files::descend(project.root(), path, true).unwrap();
    }
    let daily = Uuid::new_v4().to_string();
    let weekly = Uuid::new_v4().to_string();
    let archive = root.join(format!("full/{weekly}.zip"));
    full::create(&project, &archive, false).unwrap();
    let raw = fs::read(&archive).unwrap();
    let mut blocks = vec![];
    for data in raw.chunks(256 * 1024) {
        let hash = format!("{:x}", <sha2::Sha256 as sha2::Digest>::digest(data));
        files::atomic(&objects.join(&hash), data, true).unwrap();
        blocks.push(hash);
    }
    let path = snapshots.join(format!("{daily}.json"));
    let m = json!({"version":1,"blocks":blocks,"size":raw.len()});
    files::atomic(&path, &serde_json::to_vec(&m).unwrap(), false).unwrap();
    let index = root.join("index.json");
    let legacy = json!({"version":1,"records":[{"kind":"incremental","id":daily,"published":base},
        {"kind":"full","id":weekly,"published":base}]});
    files::atomic(&index, &serde_json::to_vec(&legacy).unwrap(), false).unwrap();
    files::atomic(&archive, b"damaged", true).unwrap();
    assert!(run(&project, base, false).is_err());
    assert_eq!(read(&index), legacy);
    files::atomic(&archive, &raw, true).unwrap();
    assert_eq!(run(&project, base, false).unwrap()["backup"], daily);
    let current = read(&index);
    assert_eq!(current["version"], 2);
    assert_eq!(current["records"].as_array().unwrap().len(), 2);
    for r in current["records"].as_array().unwrap() {
        assert_eq!(r["receipt"]["sha256"].as_str().unwrap().len(), 64);
    }
    assert_eq!(read(&path), m);
    let output = project.state().join("v1.zip");
    incremental::materialize(&repo, &daily, &output).unwrap();
    assert_eq!(fs::read(&output).unwrap(), raw);
}
