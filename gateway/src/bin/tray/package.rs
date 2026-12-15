//! Only accept the fixed, single-disk, descriptor-free Deflate format emitted
//! by the Windows release packer. No archive path is ever used for extraction.
use crate::updates::{FILES, Manifest, Release, Result, ensure, sha, write_new};
use std::{collections::BTreeMap, fs, io::Read, path::Path};
const INVALID: &str = "发行包损坏或格式不受支持。未修改原安装。";
const MAX_TOTAL: usize = 192 * 1024 * 1024;
fn slice(b: &[u8], at: usize, n: usize) -> Result<&[u8]> {
    b.get(at..at.checked_add(n).ok_or(INVALID)?)
        .ok_or_else(|| INVALID.into())
}
fn u16_at(b: &[u8], at: usize) -> Result<usize> {
    Ok(u16::from_le_bytes(slice(b, at, 2)?.try_into().unwrap()) as usize)
}
fn u32_at(b: &[u8], at: usize) -> Result<usize> {
    Ok(u32::from_le_bytes(slice(b, at, 4)?.try_into().unwrap()) as usize)
}
pub struct Package {
    pub manifest: Manifest,
    data: BTreeMap<&'static str, Vec<u8>>,
}
impl Package {
    pub fn matches(&self, name: &str, bytes: &[u8]) -> bool {
        self.data.get(name).is_some_and(|v| v.as_slice() == bytes)
    }
    pub fn unpack(zip: &[u8], release: &Release) -> Result<Self> {
        ensure(
            release.ready() && zip.len() as u64 == release.bytes && sha(zip) == release.hash,
            INVALID,
        )?;
        let end = zip.len().checked_sub(22).ok_or(INVALID)?;
        let record = &zip[end..];
        ensure(
            &record[..4] == b"PK\x05\x06"
                && u32_at(record, 4)? == 0
                && u16_at(record, 8)? == FILES.len()
                && u16_at(record, 10)? == FILES.len()
                && u16_at(record, 20)? == 0,
            INVALID,
        )?;
        let directory = u32_at(record, 16)?;
        ensure(directory + u32_at(record, 12)? == end, INVALID)?;
        let mut pos = directory;
        let mut offset = 0;
        let mut total = 0;
        let mut data = BTreeMap::new();
        for _ in FILES {
            let entry = slice(zip, pos, 46)?;
            let len = u16_at(entry, 28)?;
            let name = slice(zip, pos + 46, len)?;
            let key = FILES
                .into_iter()
                .find(|s| s.as_bytes() == name)
                .ok_or(INVALID)?;
            ensure(
                !data.contains_key(key)
                    && &entry[..4] == b"PK\x01\x02"
                    && entry[5] == 0
                    && u16_at(entry, 8)? == 0
                    && u16_at(entry, 10)? == 8
                    && u16_at(entry, 30)? == 0
                    && u16_at(entry, 32)? == 0
                    && u16_at(entry, 34)? == 0
                    && u32_at(entry, 38)? == 32
                    && u32_at(entry, 42)? == offset,
                INVALID,
            )?;
            let local = slice(zip, offset, 30)?;
            ensure(
                &local[..4] == b"PK\x03\x04"
                    && local[4..28] == entry[6..30]
                    && u16_at(local, 28)? == 0
                    && slice(zip, offset + 30, len)? == name,
                INVALID,
            )?;
            let size = u32_at(entry, 24)?;
            total += size;
            ensure(
                size > 0
                    && size <= 96 * 1024 * 1024
                    && total <= MAX_TOTAL
                    && (key != "BUILDINFO.json" || size <= 65536),
                INVALID,
            )?;
            let raw = slice(zip, offset + 30 + len, u32_at(entry, 20)?)?;
            offset += 30 + len + raw.len();
            ensure(offset <= directory, INVALID)?;
            let mut decoder = flate2::read::DeflateDecoder::new(raw);
            let mut bytes = Vec::new();
            decoder
                .by_ref()
                .take(size as u64 + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| INVALID)?;
            ensure(
                bytes.len() == size
                    && decoder.total_in() == raw.len() as u64
                    && crc32fast::hash(&bytes) as usize == u32_at(entry, 16)?,
                INVALID,
            )?;
            if key.ends_with(".exe") {
                ensure(
                    slice(&bytes, 0, 2)? == b"MZ"
                        && slice(&bytes, u32_at(&bytes, 60)?, 6)? == b"PE\x00\x00\x64\x86",
                    INVALID,
                )?;
            }
            data.insert(key, bytes);
            pos += 46 + len;
        }
        ensure(pos == end && offset == directory, INVALID)?;
        let manifest = Manifest::parse(&data["BUILDINFO.json"])?;
        ensure(
            manifest.version == release.tag
                && manifest
                    .sha256
                    .iter()
                    .all(|(name, h)| sha(&data[name.as_str()]) == *h),
            INVALID,
        )?;
        Ok(Self { manifest, data })
    }
    pub fn write(&self, dir: &Path) -> Result<()> {
        // The caller has just created this private staging directory.
        for folder in ["app", "app/omp"] {
            fs::create_dir(dir.join(folder)).map_err(|_| "无法创建升级暂存目录。")?;
        }
        for name in FILES {
            write_new(&dir.join(name), &self.data[name])?;
        }
        self.manifest.verify(dir)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn malformed_inputs_are_rejected() {
        for data in [
            vec![],
            vec![0u8; 21],
            vec![0xff; 1024],
            b"PK\x05\x06".to_vec(),
        ] {
            let release = Release {
                tag: "v0.1.1".into(),
                id: 1,
                zip_id: 2,
                checksum_id: 3,
                bytes: data.len() as u64,
                hash: sha(&data),
                checksum_hash: "a".repeat(64),
            };
            assert!(Package::unpack(&data, &release).is_err());
        }
    }
    #[test]
    #[ignore = "Supply a previously verified official archive to test the release format offline"]
    fn official_zip() {
        let mut bytes = fs::read(std::env::var_os("WORKBENCH_TEST_ARCHIVE").unwrap()).unwrap();
        let mut release = Release {
            tag: std::env::var("WORKBENCH_TEST_TAG").unwrap(),
            id: 1,
            zip_id: 2,
            checksum_id: 3,
            bytes: bytes.len() as u64,
            hash: sha(&bytes),
            checksum_hash: "a".repeat(64),
        };
        assert!(Package::unpack(&bytes, &release).is_ok());
        let good = bytes.clone();
        release.tag = "v999.0.0".into();
        assert!(Package::unpack(&good, &release).is_err());
        release.tag = std::env::var("WORKBENCH_TEST_TAG").unwrap();
        let directory = u32_at(&good, good.len() - 6).unwrap();
        for (i, change) in [
            (30, b"../".as_slice()),
            (directory + 46, b"../"),
            (directory + 38, b"\0\0\xa0\xff"),
            (directory + 24, b"\xff\xff\xff\xff"),
            (54, b"bad"),
        ] {
            bytes.clone_from(&good);
            bytes[i..i + change.len()].copy_from_slice(change);
            release.hash = sha(&bytes);
            assert!(Package::unpack(&bytes, &release).is_err());
        }
    }
}
