//! Offline A1 user-area updates. No erase, reboot, unconstrained offset or disk path is exposed.
use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};

mod image;
#[cfg(all(windows, feature = "a1-remembered-upgrades"))]
pub(crate) use image::{preservation_policy, signing_key_sha256};
mod table;
pub use table::{inspect, Table};
#[cfg(test)]
pub(super) mod tests;

const END: u64 = 4456448;
const BLOCK: usize = 512 * 1024;
const RESERVE: u64 = 64 * 1024 * 1024;
type Hashes = BTreeMap<String, String>;
pub type Progress<'a> = dyn FnMut(&str, u64, u64) -> Result<()> + 'a;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
struct Span {
    name: &'static str,
    start: u64,
    end: u64,
}
impl Span {
    fn bytes(self) -> u64 {
        (self.end - self.start) * 512
    }
}
const BOOT: Span = Span {
    name: "boot",
    start: 0,
    end: 65536,
};
const P1: Span = Span {
    name: "p1",
    start: 65536,
    end: 196608,
};
const GAP: Span = Span {
    name: "gap",
    start: 196608,
    end: 262144,
};
const P2: Span = Span {
    name: "p2",
    start: 262144,
    end: END,
};
const RESERVED: [Span; 4] = [BOOT, P1, GAP, P2];
fn data(sectors: u64) -> Span {
    Span {
        name: "p3",
        start: END,
        end: sectors,
    }
}

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Selection {
    Both,
    P1,
    P2,
}
impl Selection {
    pub fn ranges(self, sectors: u64) -> serde_json::Value {
        let keep = [BOOT, P1, GAP, P2, data(sectors)]
            .into_iter()
            .filter(|s| !self.writes().contains(s))
            .collect::<Vec<_>>();
        serde_json::json!({"write":self.writes(),"protect":keep,"end_exclusive":true,
            "sector_bytes":512,"verify":"full_readback_sha256"})
    }

    fn writes(self) -> &'static [Span] {
        match self {
            Self::Both => &[P2, P1],
            Self::P1 => &[P1],
            Self::P2 => &[P2],
        }
    }
}

pub trait Disk {
    fn sectors(&mut self) -> Result<u64>;
    fn read(&mut self, lba: u64, b: &mut [u8]) -> Result<()>;
    fn write(&mut self, block: WriteBlock<'_>) -> Result<()>;
    fn begin_writes(&mut self) -> Result<()> {
        Ok(())
    }
    fn flush_region(&mut self) -> Result<()> {
        Ok(())
    }
    // Reauthenticate a live remote source before publishing any local data.
    fn finish_read(&mut self) -> Result<()> {
        Ok(())
    }
}

// Only the executor can construct a block. Validate the actual transfer at the transport too.
pub struct WriteBlock<'a> {
    region: Span,
    lba: u64,
    b: &'a mut [u8],
}
impl<'a> WriteBlock<'a> {
    pub fn checked(self) -> Result<(u64, &'a mut [u8])> {
        ensure!(
            [P1, P2].contains(&self.region)
                && self.lba >= self.region.start
                && !self.b.is_empty()
                && self.b.len() <= BLOCK
                && self.b.len() % 512 == 0
                && self
                    .lba
                    .checked_add((self.b.len() / 512) as u64)
                    .is_some_and(|end| end <= self.region.end),
            "UNSUPPORTED_RANGE_WRITE"
        );
        Ok((self.lba, self.b))
    }
}

// Some Loaders acknowledge every command but synthesize 0xcc beyond the boot
// area. A SHA-256 of those bytes (even twice) would certify an invalid backup.
pub(super) fn reject_fill(lba: u64, bytes: &[u8]) -> Result<()> {
    for (i, probe) in bytes.chunks(2048).enumerate() {
        if probe.iter().all(|&v| v == 0xcc) {
            bail!("ROCKUSB_READ_FILL · LBA {} 起连续 {} 字节为 0xCC，疑似 Loader 限制 Read LBA。请使用支持完整 eMMC 用户区回读的 Loader。", lba + i as u64 * 4, probe.len());
        }
    }
    Ok(())
}

fn checked_read(d: &mut impl Disk, lba: u64, b: &mut [u8]) -> Result<()> {
    d.read(lba, b)?;
    reject_fill(lba, b)
}

fn sector(d: &mut impl Disk, lba: u64) -> Result<[u8; 512]> {
    let mut b = [0; 512];
    checked_read(d, lba, &mut b)?;
    Ok(b)
}
fn hash(b: &[u8]) -> String {
    hex::encode(Sha256::digest(b))
}

fn regular(path: &Path) -> Result<File> {
    ensure!(
        path.is_absolute() && fs::symlink_metadata(path)?.is_file(),
        "仅接受本地普通文件"
    );
    let f = File::open(path)?;
    ensure!(f.metadata()?.is_file(), "非普通文件");
    Ok(f)
}
pub(crate) fn small_file(path: &Path) -> Result<Vec<u8>> {
    let mut buf = vec![];
    regular(path)
        .with_context(|| format!("无法打开 {}", path.display()))?
        .take(65537)
        .read_to_end(&mut buf)?;
    ensure!(buf.len() <= 65536, "清单过大");
    Ok(buf)
}
pub fn directory(path: &Path) -> Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.recursive(true).create(path)?;
    ensure!(fs::symlink_metadata(path)?.is_dir(), "备份目录无效");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}
fn create(path: &Path) -> Result<File> {
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    Ok(options.read(true).write(true).create_new(true).open(path)?)
}
pub(crate) fn persist(dir: &Path, name: &str, value: &impl Serialize) -> Result<()> {
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer_pretty(&mut temp, value)?;
    temp.as_file().sync_all()?;
    // Windows may briefly deny a metadata rename while a scanner holds the old file.
    // Retry the local rename only. USB commands must never be retried here.
    let mut attempts = 0;
    loop {
        match temp.persist(dir.join(name)) {
            Ok(_) => break,
            Err(e)
                if cfg!(windows)
                    && attempts < 5
                    && matches!(e.error.raw_os_error(), Some(5 | 32)) =>
            {
                temp = e.file;
                std::thread::sleep(std::time::Duration::from_millis(20 << attempts));
                attempts += 1;
            }
            Err(e) => return Err(e.into()),
        }
    }
    #[cfg(unix)]
    File::open(dir)?.sync_all()?;
    Ok(())
}
fn space(dir: &Path, bytes: u64) -> Result<()> {
    ensure!(
        fs2::available_space(dir)? >= bytes + RESERVE,
        "备份目录空间不足，至少需要 {} MiB",
        (bytes + RESERVE) / 1048576
    );
    Ok(())
}

fn scan(
    s: Span,
    stage: &str,
    progress: &mut Progress,
    mut next: impl FnMut(u64, &mut [u8]) -> Result<()>,
) -> Result<String> {
    let mut buf = vec![0; BLOCK];
    let mut h = Sha256::new();
    let mut pos = s.start;
    while pos < s.end {
        let n = (s.end - pos).min((BLOCK / 512) as u64);
        let chunk = &mut buf[..n as usize * 512];
        next(pos, chunk).with_context(|| format!("{} {} · LBA {pos}", stage, s.name))?;
        h.update(&*chunk);
        pos += n;
        progress(stage, (pos - s.start) * 512, s.bytes())?;
    }
    Ok(hex::encode(h.finalize()))
}
fn file_hash(f: &mut File, s: Span, progress: &mut Progress) -> Result<String> {
    f.seek(SeekFrom::Start(s.start * 512))?;
    scan(
        s,
        &format!("校验文件 · {}", s.name),
        progress,
        |_, buf| Ok(f.read_exact(buf)?),
    )
}
fn disk_hash(d: &mut impl Disk, s: Span, progress: &mut Progress) -> Result<String> {
    scan(
        s,
        &format!("读回校验 · {}", s.name),
        progress,
        |lba, b| checked_read(d, lba, b),
    )
}

struct Source {
    path: PathBuf,
    container_sha: String,
    file: File,
    hashes: Hashes,
    sha: String,
}

#[derive(Serialize, Debug)]
pub struct Export {
    path: String,
    partition: usize,
    bytes: u64,
    sha256: String,
}

// A standalone partition backup never authorizes a write and is never a restore input.
pub fn export(
    d: &mut impl Disk,
    root: &Path,
    identity: &str,
    partition: usize,
    progress: &mut Progress,
) -> Result<Export> {
    let table = inspect(d)?;
    ensure!(
        table.identity() == identity,
        "设备或分区表已改变，请重新读取"
    );
    let s = table.span(partition)?;
    ensure!(
        !table.a1_layout || table.compatible,
        "A1 分区头校验失败，无法导出。{}",
        table.reason
    );
    space(root, s.bytes())?;
    let mut file = tempfile::NamedTempFile::new_in(root)?;
    let sha256 = scan(s, &format!("备份 p{partition}"), progress, |lba, b| {
        checked_read(d, lba, b)?;
        file.write_all(b)?;
        Ok(())
    })?;
    file.as_file().sync_all()?;
    file.rewind()?;
    let actual = scan(s, "校验备份文件", progress, |_, b| {
        Ok(file.read_exact(b)?)
    })?;
    ensure!(sha256 == actual, "分区备份 SHA-256 不匹配");
    let base = format!("p{partition}-{:032x}", rand::random::<u128>());
    let path = root.join(format!("{base}.bin"));
    d.finish_read()?;
    file.persist_noclobber(&path)?;
    let result = Export {
        path: path.display().to_string(),
        partition,
        bytes: s.bytes(),
        sha256,
    };
    persist(root, &format!("{base}.json"), &result)?;
    Ok(result)
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Backup {
    id: String,
    key: String,
    identity: String,
    sectors: u64,
    created: u64,
    hashes: Hashes,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
struct Journal {
    status: String,
    touched: Vec<String>,
    stage: String,
    next_lba: u64,
    checkpoint: u32,
    verified: Hashes,
}

#[derive(Serialize, Debug)]
pub struct Record {
    backup: Backup,
    path: String,
    journal: Journal,
}

impl Record {
    pub fn matches(&self, key: &str, identity: &str) -> bool {
        self.backup.key == key && self.backup.identity == identity
    }
    pub fn id(&self) -> &str {
        &self.backup.id
    }
}

pub(crate) fn open_record(root: &Path, id: &str) -> Result<Record> {
    ensure!(
        id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()),
        "无效备份编号"
    );
    let dir = root.join(id);
    ensure!(fs::symlink_metadata(&dir)?.is_dir(), "备份目录无效");
    let backup: Backup = serde_json::from_slice(&small_file(&dir.join("backup.json"))?)?;
    ensure!(
        id == backup.id
            && [BOOT, P1, GAP, P2, data(backup.sectors)]
                .iter()
                .all(|s| backup.hashes.contains_key(s.name)),
        "备份清单不完整"
    );
    let mut journal: Journal = serde_json::from_slice(&small_file(&dir.join("state.json"))?)?;
    if journal.status == "NEEDS_RECOVERY" {
        // Reconstruct the last acknowledged block even after a hard process exit.
        // An incomplete final append is ignored. Recovery always restores whole regions.
        let path = dir.join(format!("blocks-{:08x}.bin", journal.checkpoint));
        if path.try_exists()? {
            for entry in small_file(&path)?.chunks_exact(16) {
                let pos = u64::from_le_bytes(entry[..8].try_into().unwrap());
                if entry[8..] != (!pos).to_le_bytes() || pos > END {
                    break;
                }
                journal.next_lba = journal.next_lba.max(pos);
            }
        }
    }
    Ok(Record {
        backup,
        path: dir.display().to_string(),
        journal,
    })
}
pub fn records(root: &Path) -> Result<Vec<Record>> {
    let mut rows = vec![];
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let name = entry.file_name();
        if let Some(id) = name
            .to_str()
            .filter(|v| v.len() == 32 && v.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            if entry.path().join("backup.json").try_exists()? {
                rows.push(open_record(root, id).context("存在损坏的备份清单，请检查备份目录")?);
            }
        }
    }
    rows.sort_by_key(|r| std::cmp::Reverse(r.backup.created));
    Ok(rows)
}

fn backup(
    d: &mut impl Disk,
    root: &Path,
    key: &str,
    identity: String,
    progress: &mut Progress,
) -> Result<Record> {
    space(root, END * 512)?;
    let sectors = d.sectors()?;
    let tmp = tempfile::Builder::new()
        .prefix("pending-")
        .tempdir_in(root)?;
    directory(tmp.path())?;
    let mut output = create(&tmp.path().join("original.bin"))?;
    let mut hashes = Hashes::new();
    for s in RESERVED {
        let mut p1 = Vec::new();
        let digest = scan(s, &format!("备份 · {}", s.name), progress, |lba, b| {
            checked_read(d, lba, b)?;
            if s == P1 {
                p1.extend_from_slice(b);
            }
            output.write_all(b)?;
            Ok(())
        })?;
        if s == P1 {
            image::dtb(&p1, None)?;
        }
        hashes.insert(s.name.to_string(), digest);
    }
    output.sync_all()?;
    for s in RESERVED {
        ensure!(
            file_hash(&mut output, s, progress)? == hashes[s.name],
            "{} 备份校验失败",
            s.name
        );
    }
    drop(output);
    hashes.insert("p3".into(), disk_hash(d, data(sectors), progress)?);
    let id = format!("{:032x}", rand::random::<u128>());
    let backup = Backup {
        id: id.clone(),
        key: key.into(),
        identity,
        sectors,
        hashes,
        created: SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)?
            .as_secs(),
    };
    persist(tmp.path(), "backup.json", &backup)?;
    persist(
        tmp.path(),
        "state.json",
        &Journal {
            status: "BACKED_UP".into(),
            touched: vec![],
            stage: String::new(),
            next_lba: 0,
            checkpoint: 0,
            verified: Hashes::new(),
        },
    )?;
    d.finish_read()?;
    fs::rename(tmp.path(), root.join(&id))?;
    #[cfg(unix)]
    File::open(root)?.sync_all()?;
    open_record(root, &id)
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
pub enum Action {
    Backup,
    Update { path: PathBuf, selection: Selection },
    Restore { id: String },
}

#[derive(Serialize, Debug)]
pub struct Plan {
    pub record: Record,
    restore: bool,
    selection: Option<Selection>,
    source_sha256: String,
    expected: Hashes,
    #[serde(skip)]
    source: Option<Source>,
}
impl std::fmt::Debug for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("validated image")
    }
}
impl Plan {
    #[cfg(all(windows, feature = "a1-remembered-upgrades"))]
    pub(crate) fn signed_full_update(&self, key: &str, identity: &str, sectors: u64) -> bool {
        !self.restore
            && self.selection == Some(Selection::Both)
            && self
                .source
                .as_ref()
                .is_some_and(|s| s.sha == self.source_sha256)
            && self.record.matches(key, identity)
            && self.record.backup.sectors == sectors
            && self.record.journal.status == "BACKED_UP"
            && self.record.journal.touched.is_empty()
            && ["boot", "gap", "p1", "p2", "p3"].iter().all(|name| {
                self.record
                    .backup
                    .hashes
                    .get(*name)
                    .is_some_and(|h| h.len() == 64)
            })
    }

    pub fn image_path(&self) -> Option<&Path> {
        self.source.as_ref().map(|src| src.path.as_path())
    }

    pub fn ranges(&self) -> Result<serde_json::Value> {
        Ok(self
            .selection
            .context("备份任务没有写入范围")?
            .ranges(self.record.backup.sectors))
    }

    pub fn executable(&self) -> bool {
        self.selection.is_some()
    }
    pub fn digest(&self) -> Result<String> {
        Ok(hash(&serde_json::to_vec(self)?))
    }
}

fn recovery_selection(j: &Journal) -> Result<Selection> {
    ensure!(
        matches!(j.status.as_str(), "NEEDS_RECOVERY" | "UPDATED"),
        "此备份没有需要恢复的写入"
    );
    match j
        .touched
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["p2", "p1"] => Ok(Selection::Both),
        ["p2"] => Ok(Selection::P2),
        ["p1"] => Ok(Selection::P1),
        _ => bail!("恢复记录无效"),
    }
}

// Keep the validated snapshot private. A preview alone cannot be passed to execute().
pub struct Staged {
    source: Source,
    selection: Selection,
    identity: String,
    sectors: u64,
}

impl Staged {
    pub fn preview(&self) -> serde_json::Value {
        serde_json::json!({"image":self.source.path,"source_sha256":self.source.sha,
            "container_sha256":self.source.container_sha,"partition_sha256":self.source.hashes,
            "identity":self.identity,"capacity_sectors":self.sectors,"ranges":self.selection.ranges(self.sectors)})
    }
}

pub(super) fn check_update(d: &mut impl Disk, root: &Path, identity: &str) -> Result<Table> {
    let info = inspect(d)?;
    ensure!(
        identity == info.identity(),
        "设备或分区表已改变，请重新读取"
    );
    ensure!(
        !records(root)?
            .iter()
            .any(|r| r.backup.identity == identity && r.journal.status == "NEEDS_RECOVERY"),
        "NEEDS_RECOVERY · 请先恢复中断的任务"
    );
    ensure!(info.compatible, "{}", info.reason);
    Ok(info)
}

pub fn stage_update(
    d: &mut impl Disk,
    root: &Path,
    identity: &str,
    path: &Path,
    selection: Selection,
    progress: &mut Progress,
) -> Result<Staged> {
    let info = check_update(d, root, identity)?;
    space(root, 2 * END * 512)?;
    let source = image::stage(path, root, progress)?;
    Ok(Staged {
        source,
        selection,
        identity: identity.to_string(),
        sectors: info.sectors,
    })
}

pub fn snapshot(
    d: &mut impl Disk,
    root: &Path,
    key: &str,
    identity: &str,
    staged: Option<Staged>,
    progress: &mut Progress,
) -> Result<Plan> {
    check_update(d, root, identity)?;
    let (source, selection) = match staged {
        Some(s) => {
            ensure!(s.identity == identity, "计划目标已改变");
            (Some(s.source), Some(s.selection))
        }
        None => (None, None),
    };
    let record = backup(d, root, key, identity.to_string(), progress)?;
    let mut expected = record.backup.hashes.clone();
    let mut source_sha256 = String::new();
    if let (Some(src), Some(sel)) = (&source, selection) {
        for s in sel.writes() {
            expected.insert(s.name.into(), src.hashes[s.name].clone());
        }
        source_sha256 = src.sha.clone();
    }
    Ok(Plan {
        record,
        restore: false,
        selection,
        source_sha256,
        expected,
        source,
    })
}

pub fn prepare(
    d: &mut impl Disk,
    root: &Path,
    key: &str,
    identity: &str,
    action: Action,
    progress: &mut Progress,
) -> Result<Plan> {
    let id = match action {
        Action::Backup => return snapshot(d, root, key, identity, None, progress),
        Action::Update { path, selection } => {
            let staged = stage_update(d, root, identity, &path, selection, progress)?;
            return snapshot(d, root, key, identity, Some(staged), progress);
        }
        Action::Restore { id } => id,
    };
    let info = inspect(d)?;
    // A damaged filesystem may need restoration, but a changed layout cannot
    // safely accept the fixed spans stored by the single-slot engine.
    ensure!(info.a1_layout, "{}", info.reason);
    ensure!(
        identity == info.identity(),
        "设备或分区表已改变，请重新读取"
    );
    let pending = records(root)?
        .into_iter()
        .find(|r| r.backup.identity == identity && r.journal.status == "NEEDS_RECOVERY");
    {
        let record = open_record(root, &id)?;
        let b = &record.backup;
        ensure!(
            b.key == key && b.identity == identity && b.sectors == d.sectors()?,
            "备份不属于当前端口或设备"
        );
        ensure!(
            pending.is_none_or(|r| r.backup.id == id),
            "请先恢复最近一次中断的任务"
        );
        let selection = recovery_selection(&record.journal)?;
        let mut f = regular(&root.join(&id).join("original.bin"))?;
        ensure!(f.metadata()?.len() == END * 512, "备份文件长度错误");
        for s in RESERVED {
            f.seek(SeekFrom::Start(s.start * 512))?;
            ensure!(
                scan(s, "核验恢复备份", progress, |lba, buf| {
                    f.read_exact(buf)?;
                    reject_fill(lba, buf)
                })? == b.hashes[s.name],
                "备份文件已变更"
            );
        }
        let mut p1 = vec![0; P1.bytes() as usize];
        f.seek(SeekFrom::Start(P1.start * 512))?;
        f.read_exact(&mut p1)?;
        image::dtb(&p1, None)?;
        ensure!(
            disk_hash(d, data(b.sectors), progress)? == b.hashes["p3"],
            "数据盘内容已改变，无法确认原设备"
        );
        let expected = b.hashes.clone();
        Ok(Plan {
            record,
            restore: true,
            selection: Some(selection),
            source_sha256: String::new(),
            expected,
            source: None,
        })
    }
}

pub fn execute(
    d: &mut impl Disk,
    root: &Path,
    plan: Plan,
    progress: &mut Progress,
) -> Result<Record> {
    execute_checked(d, root, plan, progress, || Ok(()))
}

pub fn execute_checked(
    d: &mut impl Disk,
    root: &Path,
    mut plan: Plan,
    progress: &mut Progress,
    mut authorize: impl FnMut() -> Result<()>,
) -> Result<Record> {
    let selection = plan.selection.context("备份任务禁止写入")?;
    let b = &plan.record.backup;
    let dir = root.join(&b.id);
    let current = open_record(root, &b.id)?;
    ensure!(
        serde_json::to_vec(&current)? == serde_json::to_vec(&plan.record)?,
        "备份清单或任务状态已改变"
    );
    let mut original = regular(&dir.join("original.bin"))?;
    ensure!(original.metadata()?.len() == END * 512, "备份不完整");
    // Compute per-block hashes before any write. Recheck each block immediately before USB submission.
    let mut blocks = vec![];
    for s in RESERVED {
        original.seek(SeekFrom::Start(s.start * 512))?;
        let digest = scan(
            s,
            &format!("复核备份 · {}", s.name),
            progress,
            |_, buf| {
                original.read_exact(buf)?;
                Ok(())
            },
        )?;
        ensure!(digest == b.hashes[s.name], "{} 备份已改变", s.name);
    }
    let source = match plan.source.as_mut() {
        Some(src) if !plan.restore => {
            image::recheck(src, progress)?;
            &mut src.file
        }
        None if plan.restore => &mut original,
        _ => bail!("无有效写入源"),
    };
    for s in selection.writes() {
        source.seek(SeekFrom::Start(s.start * 512))?;
        let mut list = Vec::new();
        let digest = scan(
            *s,
            &format!("复核写入源 · {}", s.name),
            progress,
            |_, buf| {
                source.read_exact(buf)?;
                list.push(Sha256::digest(&*buf));
                Ok(())
            },
        )?;
        ensure!(digest == plan.expected[s.name], "{} 写入源已改变", s.name);
        blocks.push(list);
    }
    let device = inspect(d)?;
    ensure!(device.a1_layout, "{}", device.reason);
    ensure!(
        device.identity() == b.identity && d.sectors()? == b.sectors,
        "设备或分区表已改变"
    );
    for s in RESERVED {
        if plan.restore && selection.writes().contains(&s) {
            continue;
        }
        ensure!(
            disk_hash(d, s, progress)? == b.hashes[s.name],
            "设备 {} 已改变，拒绝写入",
            s.name
        );
    }
    // The Loader interface stays claimed from backup through confirmation. Persist a rollback
    // boundary BEFORE submitting the first block of each region, even if its CSW is lost.
    let j = &mut plan.record.journal;
    authorize()?;
    progress("写入前复核", 0, selection.writes()[0].bytes())?;
    d.begin_writes()?;
    j.verified.clear();
    let work = (|| -> Result<()> {
        for (index, (s, list)) in selection.writes().iter().zip(blocks).enumerate() {
            if index > 0 {
                authorize()?;
            }
            source.seek(SeekFrom::Start(s.start * 512))?;
            j.stage = format!("{} {}", if plan.restore { "恢复" } else { "写入" }, s.name);
            j.status = "NEEDS_RECOVERY".into();
            if !j.touched.iter().any(|v| v == s.name) {
                j.touched.push(s.name.to_string());
            }
            j.next_lba = s.start;
            j.checkpoint = rand::random::<u32>();
            let mut log = create(&dir.join(format!("blocks-{:08x}.bin", j.checkpoint)))?;
            persist(&dir, "state.json", j)?;
            let mut buf = vec![0; BLOCK];
            for sha in list {
                source.read_exact(&mut buf)?;
                ensure!(Sha256::digest(&buf) == sha, "源数据发生改变");
                let lba = j.next_lba;
                d.write(WriteBlock {
                    region: *s,
                    lba,
                    b: &mut buf,
                })
                .with_context(|| format!("{} · LBA {lba}", j.stage))?;
                j.next_lba += (BLOCK / 512) as u64;
                log.write_all(&j.next_lba.to_le_bytes())?;
                log.write_all(&(!j.next_lba).to_le_bytes())?;
                log.sync_data()?;
                progress(&j.stage, (j.next_lba - s.start) * 512, s.bytes())?;
            }
            ensure!(j.next_lba == s.end, "写入长度不符");
            d.flush_region()?;
            let actual = disk_hash(d, *s, progress)?;
            j.verified.insert(s.name.into(), actual.clone());
            ensure!(
                actual == plan.expected[s.name],
                "{} 读回 SHA-256 不符",
                s.name
            );
            persist(&dir, "state.json", j)?;
        }
        for s in [BOOT, GAP, P1, P2, data(b.sectors)] {
            if selection.writes().contains(&s) {
                continue;
            }
            let actual = disk_hash(d, s, progress)?;
            j.verified.insert(s.name.into(), actual.clone());
            ensure!(
                actual == b.hashes[s.name],
                "{} 保护区 SHA-256 不符，请停止操作",
                s.name
            );
        }
        ensure!(inspect(d)?.identity() == b.identity, "写入后设备信息不一致");
        d.finish_read()?;
        j.stage = "校验完成".into();
        j.status = if plan.restore { "RESTORED" } else { "UPDATED" }.into();
        persist(&dir, "state.json", j)?;
        Ok(())
    })();
    if let Err(e) = work {
        j.status = "NEEDS_RECOVERY".into();
        let _ = persist(&dir, "state.json", j);
        bail!("NEEDS_RECOVERY · {e:#}。请勿启动未完成的系统，重新核对设备后使用原备份恢复。");
    }
    Ok(plan.record)
}
