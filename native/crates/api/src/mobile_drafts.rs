//! Read only the staged MathBank Link baskets of the active library. No phone,
//! network listener, external directory, or desktop credential is involved.
use mathbank_core::{files, paths::Project};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, fs, io};

const MAX_FILE: u64 = 48 * 1024;
const MAX_DIRECTORY_ENTRIES: usize = 256;
const MAX_RESULTS: usize = 64;
pub const PATH: &str = "/api/mobile-link/drafts";

#[derive(Deserialize, Serialize)]
struct Entry {
    id: i32,
    score: u8,
}

#[derive(Deserialize, Serialize)]
pub struct Basket {
    title: String,
    #[serde(default)]
    subtitle: String,
    paper_type: String,
    questions: Vec<Entry>,
    saved: u64,
    #[serde(skip_deserializing)]
    show_notice: bool,
    #[serde(skip_deserializing)]
    show_secret: bool,
}

fn decode(data: &[u8]) -> Option<Basket> {
    // Never forward other fields (receipts, device identifiers, or paths).
    let mut basket: Basket = serde_json::from_slice(data).ok()?;
    basket.title = basket.title.trim().to_owned();
    let mut seen = HashSet::new();
    if basket.title.is_empty()
        || [&basket.title, &basket.subtitle]
            .iter()
            .any(|s| s.chars().count() > 200 || s.chars().any(char::is_control))
        || !matches!(basket.paper_type.as_str(), "quiz" | "exam" | "exam_19")
        || !(1..=253_402_300_799).contains(&basket.saved)
        || !(1..=200).contains(&basket.questions.len())
        || !basket
            .questions
            .iter()
            .all(|q| q.id > 0 && q.score <= 100 && seen.insert(q.id))
    {
        return None;
    }
    basket.show_notice = basket.paper_type != "quiz";
    basket.show_secret = basket.show_notice;
    Some(basket)
}

pub fn list(project: &Project) -> io::Result<Vec<Basket>> {
    let owners = project.state().join("mobile-link").join("owners");
    match files::descend(project.root(), &owners, false) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    }
    let mut baskets = Vec::new();
    for (index, entry) in fs::read_dir(&owners)?.enumerate() {
        if index >= MAX_DIRECTORY_ENTRIES {
            return Err(files::invalid());
        }
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if name.len() != 32
            || !name
                .bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        {
            continue;
        }
        let owner = entry.path();
        if files::descend(project.root(), &owner, false).is_err() {
            continue;
        }
        if let Some(basket) = files::read(&owner.join("basket.json"), MAX_FILE)
            .ok()
            .and_then(|bytes| decode(&bytes))
        {
            baskets.push(basket);
        }
    }
    baskets.sort_by(|a, b| b.saved.cmp(&a.saved).then_with(|| a.title.cmp(&b.title)));
    baskets.truncate(MAX_RESULTS);
    Ok(baskets)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn sample() -> Value {
        json!({"title":"周测","subtitle":"","paper_type":"quiz","revision":4,"saved":50,
               "questions":[{"id":7,"score":0},{"id":9,"score":100}]})
    }

    #[test]
    fn read_is_bounded_and_does_not_mutate_the_library() {
        let temp = tempfile::tempdir().unwrap();
        let p = Project::open(temp.path()).unwrap();
        assert!(list(&p).unwrap().is_empty());
        assert!(!p.state().exists());
        let root = p.state().join("mobile-link/owners");
        let newest = root.join("a".repeat(32));
        let older = root.join("0".repeat(32));
        for (dir, date) in [(&older, 44), (&newest, 55)] {
            fs::create_dir_all(dir).unwrap();
            let mut data = sample();
            data["saved"] = date.into();
            data["device"] = "private".into();
            fs::write(dir.join("basket.json"), data.to_string()).unwrap();
        }
        let result = serde_json::to_value(list(&p).unwrap()).unwrap();
        assert_eq!(result[0]["saved"], 55);
        assert_eq!(result[1]["saved"], 44);
        assert_eq!(result[0]["questions"], sample()["questions"]);
        assert_eq!(result[0]["show_secret"], false);
        assert!(result[0].get("device").is_none());
        assert!(!p.database().exists());
        fs::write(
            newest.join("basket.json"),
            vec![b'x'; MAX_FILE as usize + 1],
        )
        .unwrap();
        assert_eq!(list(&p).unwrap().len(), 1);
    }

    #[test]
    fn invalid_or_duplicate_ids_cannot_be_resumed() {
        for (key, val) in [
            ("title", json!("  ")),
            ("paper_type", json!("anything")),
            ("saved", json!(0)),
            ("questions", json!([{"id":9,"score":0},{"id":9,"score":9}])),
            ("questions", json!([{"id":0,"score":5}])),
            ("questions", json!([{"id":9,"score":101}])),
            ("questions", json!([{"id":"9","score":0}])),
        ] {
            let mut input = sample();
            input[key] = val;
            assert!(decode(&serde_json::to_vec(&input).unwrap()).is_none());
        }
    }

    #[cfg(unix)]
    #[test]
    fn links_never_import_a_basket_from_another_location() {
        use std::os::unix::fs::symlink;
        let tmp = tempfile::tempdir().unwrap();
        let p = Project::open(tmp.path()).unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("basket.json"), sample().to_string()).unwrap();
        let owners = p.state().join("mobile-link/owners");
        fs::create_dir_all(&owners).unwrap();
        symlink(outside.path(), owners.join("a".repeat(32))).unwrap();
        let owner = owners.join("1".repeat(32));
        fs::create_dir(&owner).unwrap();
        symlink(
            outside.path().join("basket.json"),
            owner.join("basket.json"),
        )
        .unwrap();
        assert!(list(&p).unwrap().is_empty());
    }
}
