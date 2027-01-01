//! The index is both the publication receipt and the bounded retirement journal.
use super::*;
use crate::repository::{file_id, Directory};
use sha2::{Digest, Sha256};
use std::path::PathBuf;

const INDEX_LIMIT: u64 = 2 << 20;
const MAX_RECORDS: usize = 4096;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Receipt {
    sha256: String,
    pub missing: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Record {
    pub kind: Kind,
    pub published: DateTime<Utc>,
    pub id: String,
    #[serde(default)]
    pub receipt: Option<Receipt>,
}

impl Record {
    pub fn point(&self) -> Point {
        Point {
            kind: self.kind,
            published: self.published,
        }
    }

    pub fn relative_path(&self) -> String {
        match self.kind {
            Kind::Incremental => format!("incremental/snapshots/{}.json", self.id),
            Kind::Full => format!("full/{}.zip", self.id),
        }
    }

    fn fingerprint(&self, root: &Path) -> Result<String> {
        let path = root.join(self.relative_path());
        let before = file_id(&path)?;
        let limit = match self.kind {
            Kind::Incremental => incremental::MAX_MANIFEST,
            Kind::Full => incremental::MAX_ZIP,
        };
        let mut file = files::open(&path)?;
        ensure(before.2 == 1 && file.metadata()?.len() <= limit)?;
        let mut sha = Sha256::new();
        std::io::copy(&mut file, &mut sha)?;
        ensure(file_id(&path)? == before)?;
        Ok(format!("{:x}", sha.finalize()))
    }

    pub fn stamp(&mut self, root: &Path, info: &Value) -> Result<()> {
        let missing = info["missing_upload_count"]
            .as_u64()
            .ok_or(Failure::Invalid)?;
        ensure(self.kind == Kind::Incremental || missing == 0)?;
        self.receipt = Some(Receipt {
            sha256: self.fingerprint(root)?,
            missing,
        });
        Ok(())
    }

    pub fn missing(&self) -> Result<u64> {
        self.receipt
            .as_ref()
            .map(|r| r.missing)
            .ok_or(Failure::Invalid)
    }

    pub fn check(&self, root: &Path) -> Result<()> {
        let receipt = self.receipt.as_ref().ok_or(Failure::Invalid)?;
        ensure(receipt.sha256 == self.fingerprint(root)?)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Index {
    version: u8,
    #[serde(default)]
    owner: String,
    pub records: Vec<Record>,
    #[serde(default)]
    pub retiring: Vec<Record>,
    #[serde(default)]
    checksum: String,
}

impl Index {
    fn digest(&self) -> Result<String> {
        Ok(format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&(
                self.version,
                &self.owner,
                &self.records,
                &self.retiring
            ))?)
        ))
    }

    pub fn plan(&self, now: DateTime<Utc>) -> Result<automatic_policy::Plan> {
        let points = self.records.iter().map(Record::point).collect::<Vec<_>>();
        automatic_policy::plan_verified(now, &points, |i| {
            matches!(self.records[i].missing(), Ok(0))
        })
        .ok_or(Failure::Invalid)
    }
}

pub(super) struct Store<'a> {
    pub project: &'a Project,
    pub root: PathBuf,
    dirs: Vec<Directory>,
    pub repo: incremental::Repository,
    pub index: Index,
    original: Option<Vec<u8>>,
}

impl<'a> Store<'a> {
    fn owner(&self) -> Result<String> {
        let ids = self.dirs.iter().map(|d| d.id).collect::<Vec<_>>();
        let database = file_id(&self.project.database())?;
        ensure(database.2 == 1)?;
        let identity = (
            self.project.instance_id().map_err(|_| Failure::Invalid)?,
            database,
            ids,
            self.repo.ids(),
        );
        Ok(format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&identity)?)
        ))
    }

    pub fn open(project: &'a Project, now: DateTime<Utc>) -> Result<Self> {
        mathbank_storage::native_library::verify(project).map_err(|_| Failure::Invalid)?;
        let root = project.state().join(STORE_NAME);
        files::descend(project.root(), &root, true)?;
        let path = root.join("index.json");
        let original = match files::read(&path, INDEX_LIMIT) {
            Ok(bytes) => Some(bytes),
            Err(e) if e.kind() == ErrorKind::NotFound && fs::read_dir(&root)?.next().is_none() => {
                None
            }
            Err(e) => return Err(e.into()),
        };
        let fresh = original.is_none();
        let mut index: Index = match &original {
            Some(bytes) => serde_json::from_slice(bytes)?,
            None => Index {
                version: 2,
                owner: String::new(),
                records: vec![],
                retiring: vec![],
                checksum: String::new(),
            },
        };
        let upgrade = index.version == 1;
        if upgrade {
            ensure(
                index.owner.is_empty()
                    && index.checksum.is_empty()
                    && index.retiring.is_empty()
                    && index.records.iter().all(|r| r.receipt.is_none()),
            )?;
        } else {
            ensure(index.version == 2 && (fresh || index.checksum == index.digest()?))?;
        }
        ensure(index.records.len() + index.retiring.len() <= MAX_RECORDS)?;
        let mut ids = HashSet::new();
        for entry in index.records.iter().chain(&index.retiring) {
            ensure(
                entry.published <= now
                    && ids.insert(entry.id.as_str())
                    && Uuid::parse_str(&entry.id).is_ok_and(|s| s.to_string() == entry.id),
            )?;
        }
        let dir = root.join("incremental");
        let full = root.join("full");
        for path in [&full, &dir] {
            files::descend(&root, path, fresh)?;
        }
        let dirs = [project.root(), &project.state(), &root, &full]
            .into_iter()
            .map(Directory::open)
            .collect::<Result<Vec<_>>>()?;
        let repo = incremental::Repository::open(&dir, fresh, true)?;
        // A legacy entry earns a receipt only after the full archive has
        // been reconstructed and verified. A partial upgrade never commits.
        if upgrade {
            for record in &mut index.records {
                let before = record.fingerprint(&root)?;
                let info = match record.kind {
                    Kind::Incremental => {
                        let tmp = tempfile::tempdir_in(&root)?;
                        repo.materialize(&record.id, &tmp.path().join("verify.zip"))?
                    }
                    Kind::Full => full::verify(&root.join(record.relative_path()))?,
                };
                record.stamp(&root, &info)?;
                ensure(before == record.fingerprint(&root)?)?;
            }
        }
        let mut store = Self {
            project,
            root,
            dirs,
            repo,
            index,
            original,
        };
        if fresh || upgrade {
            store.index.version = 2;
            store.index.owner = store.owner()?;
            store.save()?;
        }
        store.confirm()?;
        for record in &store.index.records {
            record.check(&store.root)?;
        }
        Ok(store)
    }

    pub fn confirm(&self) -> Result<()> {
        for dir in &self.dirs {
            dir.check()?;
        }
        self.repo.check()?;
        ensure(self.owner()? == self.index.owner)?;
        let path = self.root.join("index.json");
        match &self.original {
            Some(bytes) => {
                ensure(file_id(&path)?.2 == 1 && files::read(&path, INDEX_LIMIT)? == *bytes)
            }
            None => ensure(
                path.symlink_metadata()
                    .is_err_and(|e| e.kind() == ErrorKind::NotFound),
            ),
        }
    }

    pub fn save(&mut self) -> Result<()> {
        self.confirm()?;
        ensure(self.index.records.len() + self.index.retiring.len() <= MAX_RECORDS)?;
        self.index.checksum = self.index.digest()?;
        let bytes = serde_json::to_vec(&self.index)?;
        ensure(bytes.len() as u64 <= INDEX_LIMIT)?;
        files::atomic(
            &self.root.join("index.json"),
            &bytes,
            self.original.is_some(),
        )?;
        self.original = Some(bytes);
        self.confirm()
    }
}
