//! A catalog covers at most 256 KiB of consecutive database pages. Each
//! logical page names a slot in an immutable compressed pack. No checkpoint
//! needs another checkpoint, a mutable index, or an unbounded page table.
use super::*;
use flate2::{write::ZlibEncoder, Compression, Decompress, FlushDecompress, Status};
use std::collections::BTreeMap;

const ENTRY: usize = 64 + 4 + 2 + 2;
const PACK_LIMIT: usize = BLOCK - 1024;

pub(super) fn catalog_size(version: u8, len: usize, page: usize) -> usize {
    len / page * if version == 2 { 64 } else { ENTRY }
}

struct Pack<'a> {
    hash: &'a str,
    size: usize,
    slots: Vec<Option<usize>>,
}

impl Pack<'_> {
    fn expand(&self, objects: &Path, page: usize) -> Result<Vec<u8>> {
        let data = checked_block(objects, self.hash, self.size)?;
        let length = self.slots.len() * (page + 2);
        let mut out = vec![0; length + 1];
        let mut decoder = Decompress::new(true);
        let status = decoder
            .decompress(&data, &mut out, FlushDecompress::Finish)
            .map_err(|_| Failure::Invalid)?;
        ensure(
            status == Status::StreamEnd
                && decoder.total_in() == data.len() as u64
                && decoder.total_out() == length as u64,
        )?;
        for (slot, row) in out[..length].chunks_exact(page + 2).enumerate() {
            if let Some(n) = self.slots[slot] {
                ensure(u16::from_le_bytes([row[0], row[1]]) as usize == n)?;
            }
        }
        out.truncate(length);
        Ok(out)
    }
}

// The fixed-width format bounds index allocation before opening any packs.
// A slot cannot be selected twice. Repack when less than half survives.
fn packs(catalog: &[u8], page: usize) -> Result<Vec<Pack<'_>>> {
    ensure(
        !catalog.is_empty()
            && catalog.len().is_multiple_of(ENTRY)
            && catalog.len() / ENTRY <= BLOCK / page,
    )?;
    let mut groups = BTreeMap::new();
    for (number, row) in catalog.as_chunks::<ENTRY>().0.iter().enumerate() {
        let hash = std::str::from_utf8(&row[..64]).map_err(|_| Failure::Invalid)?;
        let size = u32::from_le_bytes(row[64..68].try_into().unwrap()) as usize;
        let count = u16::from_le_bytes([row[68], row[69]]) as usize;
        let slot = u16::from_le_bytes([row[70], row[71]]) as usize;
        ensure(
            valid_key(hash)
                && (1..=BLOCK).contains(&size)
                && count <= PACK_LIMIT / (page + 2)
                && slot < count,
        )?;
        let pack = groups.entry(hash).or_insert_with(|| Pack {
            hash,
            size,
            slots: vec![None; count],
        });
        ensure(
            pack.size == size
                && pack.slots.len() == count
                && pack.slots[slot].replace(number).is_none(),
        )?;
    }
    ensure(
        groups
            .values()
            .all(|p| p.slots.iter().flatten().count() * 2 >= p.slots.len()),
    )?;
    Ok(groups.into_values().collect())
}

pub(super) fn references(
    version: u8,
    catalog: &[u8],
    page: usize,
    mut visit: impl FnMut(&str, usize) -> Result<()>,
) -> Result<()> {
    if version == 2 {
        for row in catalog.as_chunks::<64>().0 {
            let hash = std::str::from_utf8(row).map_err(|_| Failure::Invalid)?;
            ensure(valid_key(hash))?;
            visit(hash, page)?;
        }
    } else {
        for pack in packs(catalog, page)? {
            visit(pack.hash, pack.size)?;
        }
    }
    Ok(())
}

pub(super) fn restore(
    version: u8,
    catalog: &[u8],
    objects: &Path,
    page: usize,
    out: &mut impl Write,
) -> Result<()> {
    if version == 2 {
        return references(version, catalog, page, |hash, len| {
            out.write_all(&checked_block(objects, hash, len)?)?;
            Ok(())
        });
    }
    let mut raw = vec![0; catalog.len() / ENTRY * page];
    for pack in packs(catalog, page)? {
        let data = pack.expand(objects, page)?;
        for (slot, number) in pack.slots.iter().enumerate() {
            if let Some(n) = number {
                raw[n * page..(n + 1) * page]
                    .copy_from_slice(&data[slot * (page + 2) + 2..(slot + 1) * (page + 2)]);
            }
        }
    }
    out.write_all(&raw)?;
    Ok(())
}

pub(super) fn capture(
    objects: &Path,
    data: &[u8],
    page: usize,
    prior: Option<&[u8]>,
) -> Result<String> {
    let count = data.len() / page;
    let mut catalog = vec![0; count * ENTRY];
    if let Some(prior) = prior {
        for pack in packs(prior, page)? {
            let raw = pack.expand(objects, page)?;
            let mut same = vec![];
            for (slot, number) in pack.slots.iter().enumerate() {
                if let Some(n) = *number {
                    if n < count
                        && data[n * page..(n + 1) * page]
                            == raw[slot * (page + 2) + 2..(slot + 1) * (page + 2)]
                    {
                        same.push(n);
                    }
                }
            }
            if same.len() * 2 >= pack.slots.len() {
                for n in same {
                    let range = n * ENTRY..(n + 1) * ENTRY;
                    catalog[range.clone()].copy_from_slice(&prior[range]);
                }
            }
        }
    }
    let pending = (0..count)
        .filter(|n| catalog[n * ENTRY] == 0)
        .collect::<Vec<_>>();
    for batch in pending.chunks(PACK_LIMIT / (page + 2)) {
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::new(3));
        for &n in batch {
            encoder.write_all(&(n as u16).to_le_bytes())?;
            encoder.write_all(&data[n * page..(n + 1) * page])?;
        }
        let bytes = encoder.finish()?;
        ensure(bytes.len() <= BLOCK)?;
        let hash = store_object(objects, &bytes)?;
        for (slot, &n) in batch.iter().enumerate() {
            let row = &mut catalog[n * ENTRY..(n + 1) * ENTRY];
            row[..64].copy_from_slice(hash.as_bytes());
            row[64..68].copy_from_slice(&(bytes.len() as u32).to_le_bytes());
            row[68..70].copy_from_slice(&(batch.len() as u16).to_le_bytes());
            row[70..72].copy_from_slice(&(slot as u16).to_le_bytes());
        }
    }
    store_object(objects, &catalog)
}

#[test]
fn changed_pages_reuse_verified_packs_without_parent_or_slot_aliases() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for page in [512, 4096, 65536] {
        let mut data = vec![7u8; BLOCK];
        let len = catalog_size(3, data.len(), page);
        let prior = capture(root, &data, page, None).unwrap();
        let before = checked_block(root, &prior, len).unwrap();
        data[0] = 9;
        let id = capture(root, &data, page, Some(&before)).unwrap();
        let after = checked_block(root, &id, len).unwrap();
        assert_ne!(&before[..ENTRY], &after[..ENTRY]);
        assert_eq!(&before[ENTRY..], &after[ENTRY..]);
        std::fs::remove_file(root.join(prior)).unwrap();
        let mut restored = vec![];
        restore(3, &after, root, page, &mut restored).unwrap();
        assert_eq!(restored, data);
        let mut bad = after.clone();
        bad.copy_within(ENTRY..2 * ENTRY, 0);
        assert!(restore(3, &bad, root, page, &mut vec![]).is_err());
        bad = after.clone();
        bad[..ENTRY * 2].rotate_left(ENTRY);
        assert!(restore(3, &bad, root, page, &mut vec![]).is_err());
        let mut shortened = vec![];
        let key = capture(root, &data[..page], page, Some(&after)).unwrap();
        restore(
            3,
            &checked_block(root, &key, ENTRY).unwrap(),
            root,
            page,
            &mut shortened,
        )
        .unwrap();
        assert_eq!(shortened, &data[..page]);
    }
}
