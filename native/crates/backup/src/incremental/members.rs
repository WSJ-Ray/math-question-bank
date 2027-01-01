//! Shard long sequences of ZIP member blocks by content. Inserting a figure
//! changes only its neighborhood, even when thousands of later offsets move.
use super::*;

const ENTRY: usize = 68;
const MAX_CHUNKS: usize = full::MAX_FILES + 2 + MAX_ZIP.div_ceil(BLOCK as u64) as usize;
const MIN_ROWS: usize = 16;
const MAX_ROWS: usize = 256;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Shard {
    key: String,
    length: usize,
    bytes: u64,
}

pub(super) fn validate(shards: &[Shard], mut remaining: u64) -> Result<()> {
    ensure(shards.len() <= MAX_CHUNKS.div_ceil(MIN_ROWS))?;
    let mut total = 0;
    for shard in shards {
        ensure(
            valid_key(&shard.key)
                && shard.length.is_multiple_of(ENTRY)
                && (1..=MAX_ROWS * ENTRY).contains(&shard.length)
                && (1..=remaining).contains(&shard.bytes),
        )?;
        remaining -= shard.bytes;
        total += shard.length / ENTRY;
    }
    ensure(remaining == 0 && total <= MAX_CHUNKS)
}

impl Shard {
    pub fn id(&self) -> (&str, usize) {
        (&self.key, self.length)
    }

    pub fn visit(
        &self,
        objects: &Path,
        mut visit: impl FnMut(&str, usize) -> Result<()>,
    ) -> Result<()> {
        let rows = checked_block(objects, &self.key, self.length)?;
        let mut remaining = self.bytes;
        for row in rows.as_chunks::<ENTRY>().0 {
            let len = u32::from_le_bytes(row[..4].try_into().unwrap()) as usize;
            let hash = std::str::from_utf8(&row[4..]).map_err(|_| Failure::Invalid)?;
            ensure((1..=BLOCK).contains(&len) && len as u64 <= remaining && valid_key(hash))?;
            remaining -= len as u64;
            visit(hash, len)?;
        }
        ensure(remaining == 0)
    }
}

impl Manifest {
    pub(super) fn compact(&mut self, objects: &Path) -> Result<()> {
        if self.tail.len() <= MIN_ROWS {
            return Ok(());
        }
        let db = self.database.as_ref().ok_or(Failure::Invalid)?;
        let start = (db.start.div_ceil(BLOCK as u64) + db.size.div_ceil(BLOCK as u64)) as usize;
        let mut data = Vec::with_capacity(MAX_ROWS * ENTRY);
        let mut bytes = 0;
        let segments = self.segments()?;
        ensure(segments.len() == self.blocks.len())?;
        for (i, (digest, (len, _))) in self.blocks.iter().zip(segments).enumerate().skip(start) {
            data.extend_from_slice(&(len as u32).to_le_bytes());
            data.extend_from_slice(digest.as_bytes());
            bytes += len as u64;
            // A deterministic cut roughly once per 64 digests. A hard cap
            // also bounds runs of identical bytes or unusually large images.
            let cut = matches!(&digest[..2], "00" | "01" | "02" | "03");
            if (cut && data.len() >= MIN_ROWS * ENTRY)
                || data.len() >= MAX_ROWS * ENTRY
                || i + 1 == self.blocks.len()
            {
                self.shards.push(Shard {
                    key: store_object(objects, &data)?,
                    length: data.len(),
                    bytes,
                });
                data.clear();
                bytes = 0;
            }
        }
        self.tail.clear();
        self.blocks.truncate(start);
        self.validate()
    }
}
