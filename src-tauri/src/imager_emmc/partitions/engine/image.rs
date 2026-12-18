use super::*;
use ed25519_dalek::{Signature, VerifyingKey};
use flate2::bufread::GzDecoder;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader};

// A1-POC.pub, SHA256(SPKI) 8da8e2fd5055c7daf82e71b7b99c177c886a37478d540f7edb290546b1d21a55.
// The signed engineering descriptor authenticates bytes only, never authorizes a write.
const KEY: &str = "c64ec097d55cfb10fa82d354f6bfbcafb821f5ae140e3574e30637ae84311b46";

#[cfg(all(windows, feature = "a1-remembered-upgrades"))]
pub(crate) fn signing_key_sha256() -> Result<String> {
    // RFC 8410 Ed25519 SubjectPublicKeyInfo. Derive from the actual verifier.
    Ok(hash(&hex::decode(format!(
        "302a300506032b6570032100{KEY}"
    ))?))
}

#[cfg(all(windows, feature = "a1-remembered-upgrades"))]
pub(crate) fn preservation_policy() -> Value {
    json!({"allow_full_erase":false,"automatic_reboot":false,"protected_from_lba":END,
        "required_backup":["reserved","p1","p2"],"requires_existing_a1_mbr":true})
}

fn manifest(path: &Path) -> Result<Value> {
    let json = small_file(&path.with_file_name("a1-layout.json"))?;
    let sig = small_file(&path.with_file_name("a1-layout.json.sig"))?;
    let mut key = [0; 32];
    hex::decode_to_slice(KEY, &mut key)?;
    VerifyingKey::from_bytes(&key)?
        .verify_strict(&json, &Signature::from_slice(&sig)?)
        .context("A1 清单签名不可信")?;
    let m: Value = serde_json::from_slice(&json)?;
    let policy = &m["preservation_policy"];
    #[cfg(all(windows, feature = "a1-remembered-upgrades"))]
    ensure!(policy == &preservation_policy(), "R5 拒绝未知的保留策略");
    ensure!(
        m["schema"] == "lynx.a1.image.v1"
            && m["chip"] == "RK3576"
            && m["target"] == "emmc-user"
            && m["compatible"] == json!(["100ask,dshanpi-a1"])
            && m["sector_bytes"] == 512
            && m["raw_size"] == END * 512
            && m["mbr_disk_signature_hex"] == "5452574f"
            && m["executable"] == false
            && policy["protected_from_lba"] == END
            && policy["requires_existing_a1_mbr"] == true
            && policy["allow_full_erase"] == false
            && policy["automatic_reboot"] == false
            && policy["required_backup"] == json!(["reserved", "p1", "p2"]),
        "不支持的板型、扇区或保护策略"
    );
    ensure!(
        m["regions"].as_array().is_some_and(|v| v.len() == 2),
        "镜像分区数量不符"
    );
    for (i, s) in [P2, P1].iter().enumerate() {
        let r = &m["regions"][i];
        ensure!(
            r["name"] == s.name && r["source_lba"] == s.start && r["sectors"] == s.end - s.start,
            "镜像分区范围不符"
        );
    }
    Ok(m)
}

// Read only the root node's compatible property, never match a random string in a kernel.
fn compatible(b: &[u8]) -> Option<&[u8]> {
    fn be(b: &[u8], i: usize) -> Option<usize> {
        Some(u32::from_be_bytes(b.get(i..i.checked_add(4)?)?.try_into().ok()?) as usize)
    }
    let n = be(b, 4)?;
    if !(40..=2 * 1024 * 1024).contains(&n) {
        return None;
    }
    let dt = b.get(..n)?;
    let structure = be(dt, 8)?;
    let strings = be(dt, 12)?;
    let props = dt.get(structure..structure.checked_add(be(dt, 36)?)?)?;
    let names = dt.get(strings..strings.checked_add(be(dt, 32)?)?)?;
    if be(props, 0)? != 1 || *props.get(4)? != 0 {
        return None;
    }
    let mut pos = 8;
    loop {
        match be(props, pos)? {
            4 => pos += 4,
            3 => {
                let len = be(props, pos + 4)?;
                let offset = be(props, pos + 8)?;
                pos += 12;
                let value = props.get(pos..pos.checked_add(len)?)?;
                if names.get(offset..)?.starts_with(b"compatible\0") {
                    return (value == b"100ask,dshanpi-a1\0rockchip,rk3576\0").then_some(dt);
                }
                pos = (pos + len).next_multiple_of(4);
            }
            _ => return None,
        }
    }
}

pub(super) fn dtb(p1: &[u8], expected: Option<&str>) -> Result<()> {
    let file = boot_dtb(p1).context("无法读取 A1 启动分区根目录下的 rockchip.dtb")?;
    let dt = compatible(&file).context("设备树与 DshanPi A1 / RK3576 不匹配")?;
    ensure!(
        file.starts_with(&[0xd0, 0x0d, 0xfe, 0xed]) && expected.is_none_or(|sha| hash(dt) == sha),
        "设备树摘要或文件头无效"
    );
    Ok(())
}

// A1's 64 MiB ext4 boot partition uses 4 KiB blocks and inline extent trees.
// Resolve the live root directory entry: deleted DTBs in free space are not evidence.
fn boot_dtb(p1: &[u8]) -> Option<Vec<u8>> {
    const BS: usize = 4096;
    fn short(b: &[u8], offset: usize) -> usize {
        u16::from_le_bytes(b[offset..offset + 2].try_into().unwrap()) as usize
    }
    fn word(b: &[u8], offset: usize) -> usize {
        u32::from_le_bytes(b[offset..offset + 4].try_into().unwrap()) as usize
    }
    let sb = p1.get(1024..2048)?;
    if short(sb, 56) != 0xef53 || word(sb, 24) != 2 || word(sb, 20) != 0 || word(sb, 96) & 0x40 == 0
    {
        return None;
    }
    let blocks = word(sb, 4);
    let stride = short(sb, 88);
    if blocks > p1.len() / BS || !(128..=BS).contains(&stride) || !stride.is_power_of_two() {
        return None;
    }
    let p1 = p1.get(..blocks * BS)?;
    let table = word(p1.get(BS..BS + 32)?, 8).checked_mul(BS)?;
    let read_inode = |id: usize, mode: usize| -> Option<Vec<u8>> {
        if id == 0 || id > word(sb, 40) {
            return None;
        }
        let offset = table.checked_add((id - 1).checked_mul(stride)?)?;
        let inode = p1.get(offset..offset.checked_add(stride)?)?;
        let n = word(inode, 4);
        if short(inode, 0) & 0xf000 != mode
            || word(inode, 32) & 0x80000 == 0
            || word(inode, 108) != 0
            || !(1..=2 * 1024 * 1024).contains(&n)
            || short(inode, 40) != 0xf30a
            || short(inode, 46) != 0
        {
            return None;
        }
        let count = short(inode, 42);
        if !(1..=4).contains(&count) {
            return None;
        }
        let mut out = Vec::with_capacity(n);
        for extent in inode[52..52 + count * 12].chunks_exact(12) {
            let start = word(extent, 8);
            let len = short(extent, 4);
            let end = start.checked_add(len)?;
            if word(extent, 0) != out.len() / BS
                || short(extent, 6) != 0
                || len == 0
                || end > blocks
                || out.len() / BS + len > n.div_ceil(BS)
            {
                return None;
            }
            out.extend_from_slice(p1.get(start * BS..end * BS)?);
        }
        if out.len() < n {
            return None;
        }
        out.truncate(n);
        Some(out)
    };
    let root = read_inode(2, 0x4000)?;
    let mut id = None;
    for mut block in root.chunks(BS) {
        while !block.is_empty() {
            let header = block.get(..8)?;
            let len = short(header, 4);
            if len < 8 + header[6] as usize || len % 4 != 0 || len > block.len() {
                return None;
            }
            if word(header, 0) != 0 && &block[8..8 + header[6] as usize] == b"rockchip.dtb" {
                if id.is_some() {
                    return None;
                }
                id = Some(word(header, 0));
            }
            block = &block[len..];
        }
    }
    read_inode(id?, 0x8000)
}

fn extract(input: &mut impl Read, output: &mut File, progress: &mut Progress) -> Result<String> {
    let mut h = Sha256::new();
    let mut buf = vec![0; BLOCK];
    for i in 0..END * 512 / BLOCK as u64 {
        input.read_exact(&mut buf).context("镜像截断或 gzip 损坏")?;
        h.update(&buf);
        output.write_all(&buf)?;
        progress("检查镜像", (i + 1) * BLOCK as u64, END * 512)?;
    }
    ensure!(input.read(&mut [0])? == 0, "镜像有额外尾部");
    Ok(hex::encode(h.finalize()))
}

pub(super) fn stage(path: &Path, root: &Path, progress: &mut Progress) -> Result<Source> {
    let name = path
        .file_name()
        .and_then(|v| v.to_str())
        .context("镜像名称无效")?
        .to_lowercase();
    let gzip = name.ends_with(".img.gz");
    ensure!(
        gzip || name.ends_with(".img"),
        "仅支持 A1 的 .img 或 .img.gz"
    );
    let m = manifest(path).context("请将配套 a1-layout.json 和 .sig 放在镜像目录")?;
    let mut input = regular(path)?;
    let n = input.metadata()?.len();
    ensure!(
        n > 0 && n <= END * 512 && (gzip || n == END * 512),
        "镜像长度不符"
    );
    space(root, END * 512)?;
    let mut file = tempfile::tempfile_in(root)?;
    let container_sha = m[if gzip { "gzip_sha256" } else { "raw_sha256" }]
        .as_str()
        .context("缺少镜像摘要")?
        .to_string();
    let sha = if gzip {
        ensure!(
            container_sha == digest_file(&mut input, progress)?,
            "压缩包 SHA-256 不匹配"
        );
        input.rewind()?;
        let mut decoder = GzDecoder::new(BufReader::new(input));
        let digest = extract(&mut decoder, &mut file, progress)?;
        ensure!(
            decoder.into_inner().fill_buf()?.is_empty(),
            "拒绝多段或附加数据的 gzip"
        );
        digest
    } else {
        extract(&mut input, &mut file, progress)?
    };
    ensure!(m["raw_sha256"] == sha, "原始镜像 SHA-256 不匹配");
    file.rewind()?;
    let mut first = [0; 512];
    file.read_exact(&mut first)?;
    table::layout(&first, END, true)?;
    let mut p1 = vec![0; P1.bytes() as usize];
    file.seek(SeekFrom::Start(P1.start * 512))?;
    file.read_exact(&mut p1)?;
    ensure!(p1[1080..1082] == [0x53, 0xef], "p1 缺少 ext4 标记");
    dtb(
        &p1,
        Some(m["dtb_sha256"].as_str().context("缺少设备树摘要")?),
    )?;
    file.seek(SeekFrom::Start(P2.start * 512))?;
    let mut magic = [0; 4];
    file.read_exact(&mut magic)?;
    ensure!(&magic == b"hsqs", "p2 缺少 SquashFS 标记");
    let mut hashes = Hashes::new();
    for (i, s) in [P2, P1].iter().enumerate() {
        let sha = file_hash(&mut file, *s, progress)?;
        ensure!(
            m["regions"][i]["sha256"] == sha,
            "{} SHA-256 不匹配",
            s.name
        );
        hashes.insert(s.name.to_string(), sha);
    }
    Ok(Source {
        file,
        hashes,
        sha,
        path: path.to_owned(),
        container_sha,
    })
}

pub(super) fn recheck(src: &Source, progress: &mut Progress) -> Result<()> {
    let m = manifest(&src.path)?;
    ensure!(m["raw_sha256"] == src.sha, "计划中的镜像清单已改变");
    ensure!(
        digest_file(&mut regular(&src.path)?, progress)? == src.container_sha,
        "源镜像已改变，请重新生成计划"
    );
    Ok(())
}
fn digest_file(input: &mut File, progress: &mut Progress) -> Result<String> {
    let n = input.metadata()?.len();
    ensure!(n > 0 && n <= END * 512, "源镜像长度已改变");
    let mut h = Sha256::new();
    let mut buf = vec![0; BLOCK];
    let mut left = n;
    while left != 0 {
        let bytes = left.min(BLOCK as u64) as usize;
        input.read_exact(&mut buf[..bytes])?;
        h.update(&buf[..bytes]);
        left -= bytes as u64;
        progress("复核源镜像", n - left, n)?;
    }
    ensure!(input.read(&mut [0])? == 0, "源镜像长度已改变");
    Ok(hex::encode(h.finalize()))
}
