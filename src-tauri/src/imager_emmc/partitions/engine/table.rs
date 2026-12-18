use super::*;
use std::collections::HashSet;

fn le32(b: &[u8]) -> u32 {
    u32::from_le_bytes(b[..4].try_into().unwrap())
}
fn le64(b: &[u8]) -> u64 {
    u64::from_le_bytes(b[..8].try_into().unwrap())
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Partition {
    index: usize,
    start: u64,
    end: u64,
    kind: String,
    name: String,
    fs: String,
    uuid: String,
}

#[derive(Serialize, Debug)]
pub struct Table {
    pub scheme: &'static str,
    pub sectors: u64,
    sector_bytes: u64,
    mbr_sha256: String,
    partitions: Vec<Partition>,
    #[serde(skip)]
    pub a1_layout: bool,
    pub compatible: bool,
    pub reason: String,
}

fn validate(rows: &[Partition], min: u64, limit: u64) -> Result<()> {
    let mut spans: Vec<_> = rows.iter().map(|p| (p.start, p.end)).collect();
    spans.sort_unstable();
    let mut prev = min;
    for (start, end) in spans {
        ensure!(
            prev <= start && start < end && end <= limit,
            "分区越界、重叠或长度无效"
        );
        prev = end;
    }
    Ok(())
}

fn mbr_rows(mbr: &[u8], sectors: u64) -> Result<Vec<Partition>> {
    ensure!(
        mbr.len() == 512 && mbr[510..] == [0x55, 0xaa],
        "MBR 签名无效"
    );
    let mut rows = vec![];
    for (i, e) in mbr[446..510].chunks_exact(16).enumerate() {
        if e.iter().all(|v| *v == 0) {
            continue;
        }
        ensure!(matches!(e[0], 0 | 0x80) && e[4] != 0, "MBR 分区项无效");
        ensure!(!matches!(e[4], 0x05 | 0x0f | 0x85), "不支持扩展分区");
        let start = le32(&e[8..]) as u64;
        rows.push(Partition {
            index: i + 1,
            start,
            end: start + le32(&e[12..]) as u64,
            kind: format!("{:02x}", e[4]),
            name: String::new(),
            fs: String::new(),
            uuid: String::new(),
        });
    }
    validate(&rows, 1, sectors)?;
    Ok(rows)
}

pub(super) fn layout(mbr: &[u8], sectors: u64, source: bool) -> Result<()> {
    let rows = mbr_rows(mbr, sectors)?;
    ensure!(&mbr[440..444] == b"OWRT", "非 A1 OpenWrt 分区签名");
    // AB1 splits the old p2 across two root slots and raw boot banks. This
    // diagnostic also reaches the desktop's read-only preview and MCP.
    if let [p1, a, data, b] = rows.as_slice() {
        if (p1.start, p1.end) == (P1.start, P1.end)
            && (a.start, a.end) == (P2.start, 2_293_760)
            && (b.start, b.end) == (a.end, 4_325_376)
            && (data.start, data.end) == (END, sectors)
        {
            bail!("检测到 A1 AB1 双槽布局。请使用 LYNX AB1 和签名 .a1up 升级包，勿使用整盘烧录或旧版 p1/p2 写入。");
        }
    }
    ensure!(
        if source {
            sectors == END
        } else {
            sectors > END
        },
        "容量不足或镜像长度不符"
    );
    let mut spans = vec![P1, P2];
    if !source {
        spans.push(data(sectors));
    }
    ensure!(
        rows.len() == spans.len()
            && rows
                .iter()
                .zip(spans)
                .enumerate()
                .all(|(i, (p, s))| p.index == i + 1
                    && p.kind == "83"
                    && (p.start, p.end) == (s.start, s.end)),
        "A1 分区数量、类型或边界不匹配"
    );
    Ok(())
}

#[derive(PartialEq)]
struct Gpt {
    first: u64,
    last: u64,
    guid: [u8; 16],
    entry: usize,
    bytes: Vec<u8>,
}

fn gpt(disk: &mut impl Disk, sectors: u64, primary: bool) -> Result<Gpt> {
    ensure!(sectors >= 6, "GPT 容量无效");
    let (here, other) = if primary {
        (1, sectors - 1)
    } else {
        (sectors - 1, 1)
    };
    let mut h = sector(disk, here)?;
    ensure!(
        &h[..8] == b"EFI PART" && le32(&h[8..]) == 0x10000,
        "GPT 头无效"
    );
    let size = le32(&h[12..]) as usize;
    let checksum = le32(&h[16..]);
    h[16..20].fill(0);
    ensure!(
        (92..=512).contains(&size) && crc32fast::hash(&h[..size]) == checksum,
        "GPT 头 CRC 错误"
    );
    let first = le64(&h[40..]);
    let last = le64(&h[48..]);
    let offset = le64(&h[72..]);
    let count = le32(&h[80..]) as usize;
    let entry = le32(&h[84..]) as usize;
    ensure!(
        le64(&h[24..]) == here
            && le64(&h[32..]) == other
            && first <= last
            && first > 1
            && last < sectors - 1,
        "GPT 边界无效"
    );
    ensure!(
        (1..=4096).contains(&count)
            && (128..=4096).contains(&entry)
            && entry.is_power_of_two()
            && count * entry <= 4 * 1024 * 1024,
        "GPT 项数量或大小无效"
    );
    let n = (count * entry).div_ceil(512) as u64;
    let end = offset.checked_add(n).context("GPT 溢出")?;
    ensure!(
        if primary {
            offset >= 2 && end <= first
        } else {
            offset > last && end <= here
        },
        "GPT 数组越界"
    );
    let mut bytes = vec![0; n as usize * 512];
    for (i, chunk) in bytes.chunks_mut(BLOCK).enumerate() {
        checked_read(disk, offset + (i * BLOCK / 512) as u64, chunk)?;
    }
    bytes.truncate(count * entry);
    ensure!(
        crc32fast::hash(&bytes) == le32(&h[88..]),
        "GPT 数组 CRC 错误"
    );
    Ok(Gpt {
        first,
        last,
        guid: h[56..72].try_into().unwrap(),
        entry,
        bytes,
    })
}

fn gpt_rows(disk: &mut impl Disk, sectors: u64) -> Result<Vec<Partition>> {
    let g = gpt(disk, sectors, true)?;
    ensure!(g == gpt(disk, sectors, false)?, "主、备 GPT 不一致");
    let mut ids = HashSet::new();
    let mut rows = vec![];
    for (i, e) in g.bytes.chunks_exact(g.entry).enumerate() {
        if e[..16] == [0; 16] {
            continue;
        }
        ensure!(
            e[16..32] != [0; 16] && ids.insert(&e[16..32]),
            "GPT 分区 GUID 缺失或重复"
        );
        let name = e[56..128]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .take_while(|c| *c != 0)
            .collect::<Vec<_>>();
        rows.push(Partition {
            index: i + 1,
            start: le64(&e[32..]),
            end: le64(&e[40..]).checked_add(1).context("GPT 分区溢出")?,
            name: String::from_utf16_lossy(&name),
            kind: hex::encode(&e[..16]),
            fs: String::new(),
            uuid: String::new(),
        });
    }
    validate(&rows, g.first, g.last + 1)?;
    Ok(rows)
}

fn probe(b: &[u8]) -> (&'static str, String, String) {
    if b.get(1080..1082) == Some(&[0x53, 0xef]) {
        let label = String::from_utf8_lossy(&b[1144..1160])
            .trim_end_matches('\0')
            .to_owned();
        return (
            if le32(&b[1120..]) & 0x40 != 0 {
                "ext4"
            } else {
                "ext2/3"
            },
            hex::encode(&b[1128..1144]),
            label,
        );
    }
    let fs = if b.starts_with(b"hsqs") {
        "SquashFS"
    } else if b.get(1024..1028) == Some(&[0x10, 0x20, 0xf5, 0xf2]) {
        "F2FS"
    } else if &b[82..90] == b"FAT32   " {
        "FAT32"
    } else if &b[3..11] == b"NTFS    " {
        "NTFS"
    } else {
        "未知"
    };
    (fs, String::new(), String::new())
}

fn valid_data(p: &Partition) -> bool {
    p.fs == "ext4" && p.name == "A1DATA" && p.uuid.len() == 32 && p.uuid != "0".repeat(32)
}
pub fn inspect(disk: &mut impl Disk) -> Result<Table> {
    let sectors = disk.sectors()?;
    ensure!((2..=u32::MAX as u64).contains(&sectors), "eMMC 容量无效");
    let mbr = sector(disk, 0)?;
    let mut rows = mbr_rows(&mbr, sectors)?;
    let is_gpt = rows.iter().any(|r| r.kind == "ee");
    if is_gpt {
        ensure!(
            rows.len() == 1 && rows[0].start == 1 && rows[0].end == sectors,
            "不支持混合或损坏的 GPT 保护表"
        );
        rows = gpt_rows(disk, sectors)?;
    }
    for p in &mut rows {
        let mut b = vec![0; (p.end - p.start).min(4) as usize * 512];
        checked_read(disk, p.start, &mut b).with_context(|| format!("检查 p{} 分区头", p.index))?;
        let (fs, uuid, label) = probe(&b);
        p.fs = fs.into();
        p.uuid = uuid;
        if p.name.is_empty() {
            p.name = label;
        }
    }
    let geometry = layout(&mbr, sectors, false);
    let a1_layout = geometry.is_ok();
    let check = geometry.and_then(|_| {
        ensure!(
            rows[0].fs == "ext4" && rows[1].fs == "SquashFS",
            "p1 或 p2 文件系统不匹配"
        );
        ensure!(valid_data(&rows[2]), "未识别到 A1DATA 数据盘");
        Ok(())
    });
    Ok(Table {
        scheme: if is_gpt { "GPT" } else { "MBR" },
        sectors,
        sector_bytes: 512,
        mbr_sha256: hash(&mbr),
        partitions: rows,
        a1_layout,
        compatible: check.is_ok(),
        reason: check.err().map(|e| e.to_string()).unwrap_or_default(),
    })
}

impl Table {
    #[cfg(feature = "a1-ui-test")]
    pub fn valid_data_partition(&self) -> bool {
        self.a1_layout && self.partitions.get(2).is_some_and(valid_data)
    }
    pub(super) fn span(&self, index: usize) -> Result<Span> {
        let p = self
            .partitions
            .iter()
            .find(|p| p.index == index)
            .context("没有该分区")?;
        Ok(Span {
            name: "export",
            start: p.start,
            end: p.end,
        })
    }
    pub fn identity(&self) -> String {
        if self.scheme == "GPT" {
            return hash(&serde_json::to_vec(self).expect("serializable GPT fields"));
        }
        hash(
            format!(
                "{}:{}:{}",
                self.sectors,
                self.mbr_sha256,
                self.partitions
                    .get(2)
                    .map(|v| v.uuid.as_str())
                    .unwrap_or_default()
            )
            .as_bytes(),
        )
    }
}
