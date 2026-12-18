//! A1AB0001, matching the board's /usr/libexec/a1-fw parser.
use super::Result;
use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{fs, io::Read, path::Path};

const MIB: usize = 1 << 20;
const BOOT: usize = 24 * MIB;
const HEADER: usize = 4096;
const SIGNED: usize = HEADER - 64;
// Raw Ed25519 key in the AB1 engineer firmware's SPKI. Never take a key from the package.
const ENGINEERING_KEY: [u8; 32] = [
    198, 78, 192, 151, 213, 92, 251, 16, 250, 130, 211, 84, 246, 191, 188, 175, 184, 33, 245, 174,
    20, 14, 53, 116, 227, 6, 55, 174, 132, 49, 27, 70,
];

#[derive(Deserialize, Serialize)]
#[serde(rename_all(deserialize = "PascalCase"), deny_unknown_fields)]
pub struct Manifest {
    board: String,
    pub version: String,
    pub payload: String,
    root: String,
    boot: String,
    length: usize,
}

#[derive(Serialize)]
pub struct Package {
    #[serde(flatten)]
    pub manifest: Manifest,
    pub size: u64,
    pub sha256: String,
    signature: &'static str,
    key_sha256: String,
}

fn read_header(header: &[u8; HEADER], size: u64) -> Result<Manifest> {
    if &header[..8] != b"A1AB0001" {
        return Err("AB1_MAGIC");
    }
    let vk = VerifyingKey::from_bytes(&ENGINEERING_KEY).map_err(|_| "AB1_KEY")?;
    let sig = Signature::from_slice(&header[SIGNED..]).map_err(|_| "AB1_SIGNATURE")?;
    vk.verify_strict(&header[..SIGNED], &sig)
        .map_err(|_| "AB1_SIGNATURE")?;
    let s = std::str::from_utf8(&header[8..SIGNED]).map_err(|_| "AB1_MANIFEST")?;
    let m: Manifest = serde_json::from_str(s.trim_end_matches('\0')).map_err(|_| "AB1_MANIFEST")?;
    if m.board != "100ask,dshanpi-a1:ab1"
        || m.length as u64 != size - (HEADER + BOOT) as u64
        || m.version.is_empty()
        || m.version.len() > 128
        || !m
            .version
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._+-".contains(&c))
    {
        return Err("AB1_MANIFEST");
    }
    Ok(m)
}

pub fn inspect(path: &Path) -> Result<Package> {
    if !path
        .extension()
        .is_some_and(|v| v.eq_ignore_ascii_case("a1up"))
    {
        return Err("AB1_CAPSULE_REQUIRED");
    }
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        let name = path.to_string_lossy();
        if matches!(path.components().next(), Some(Component::Prefix(p)) if !matches!(p.kind(),Prefix::Disk(_)))
            || name.chars().skip(2).any(|c| c == ':')
        {
            return Err("AB1_LOCAL_FILE");
        }
    }
    let md = fs::symlink_metadata(path).map_err(|_| "AB1_LOCAL_FILE")?;
    if !md.is_file() {
        return Err("AB1_LOCAL_FILE");
    }
    let mut options = fs::OpenOptions::new();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(1); // FILE_SHARE_READ only during validation.
    }
    let mut file = options
        .read(true)
        .open(path)
        .map_err(|_| "AB1_LOCAL_FILE")?;
    let meta = file.metadata().map_err(|_| "AB1_LOCAL_FILE")?;
    let size = meta.len();
    if !meta.is_file() || size <= (HEADER + BOOT + MIB) as u64 || size > (384 * MIB) as u64 {
        return Err("AB1_SIZE");
    }
    let mut header = [0u8; HEADER];
    file.read_exact(&mut header).map_err(|_| "AB1_READ")?;
    let m = read_header(&header, size)?;
    let mut full = Sha256::new();
    full.update(header);
    let mut payload = Sha256::new();
    let mut boot = Sha256::new();
    let mut root = Sha256::new();
    let mut buf = vec![0; MIB];
    let body = size as usize - HEADER;
    for offset in (0..body).step_by(MIB) {
        let chunk = &mut buf[..MIB.min(body - offset)];
        file.read_exact(chunk).map_err(|_| "AB1_READ")?;
        if (offset == 0 && &chunk[56..60] != b"ARM\x64")
            || (offset == 23 * MIB && !chunk.starts_with(b"\xd0\x0d\xfe\xed"))
            || (offset == BOOT && !chunk.starts_with(b"hsqs"))
        {
            return Err("AB1_FORMAT");
        }
        full.update(&*chunk);
        payload.update(&*chunk);
        if offset < BOOT {
            boot.update(&*chunk);
        } else {
            root.update(&*chunk);
        }
    }
    if file.read(&mut buf[..1]).map_err(|_| "AB1_READ")? != 0 {
        return Err("AB1_SIZE");
    }
    if format!("{:x}", boot.finalize()) != m.boot
        || format!("{:x}", root.finalize()) != m.root
        || format!("{:x}", payload.finalize()) != m.payload
    {
        return Err("AB1_DIGEST");
    }
    Ok(Package {
        manifest: m,
        size,
        sha256: format!("{:x}", full.finalize()),
        signature: "Ed25519",
        key_sha256: format!("{:x}", Sha256::digest(ENGINEERING_KEY)),
    })
}
