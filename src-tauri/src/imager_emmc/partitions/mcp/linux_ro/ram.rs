//! R4 is the only adapter with a write capability. The ordinary Linux Device
//! remains read-only. Each approved operation creates a temporary sequential sink.
use super::*;
#[cfg(test)]
mod tests;

const BLOCK: usize = 524288;

#[derive(Clone, Serialize)]
struct Range {
    partition: &'static str,
    offset: u64,
    length: u64,
    sha256: String,
}
#[derive(Serialize)]
pub(super) struct Permit {
    version: u8,
    permit_id: String,
    operation: &'static str,
    boot_id: String,
    cid_sha256: String,
    mbr_sha256: String,
    backup_id: String,
    plan_sha256: String,
    ranges: Vec<Range>,
}
impl Permit {
    fn new(proof: &Proof, plan: &Plan, sha: &str) -> Result<Self> {
        ensure!(
            !proof.read_only && proof.ram_root == Some(true) && is_hex(sha, 64),
            READ_ONLY_ERROR
        );
        let summary = json!(plan);
        let restore = summary["restore"] == true;
        let table = plan.ranges()?;
        let regions = table["write"].as_array().context("缺少分区范围")?;
        let mut ranges = Vec::new();
        for (name, start, end) in [("p2", 262144_u64, 4456448_u64), ("p1", 65536, 196608)] {
            if restore && name == "p1" && regions.len() == 1 {
                break;
            }
            let i = ranges.len();
            let item = regions.get(i).context("需要完整的 p2、p1 计划")?;
            ensure!(
                item["name"] == name && item["start"] == start && item["end"] == end,
                "禁止修改 A1 固定范围或顺序"
            );
            let hash = summary["expected"][name].as_str().context("缺少分区摘要")?;
            ensure!(is_hex(hash, 64), "无效分区摘要");
            ranges.push(Range {
                partition: name,
                offset: start * 512,
                length: (end - start) * 512,
                sha256: hash.into(),
            });
        }
        ensure!(regions.len() == ranges.len(), "禁止额外分区");
        Ok(Self {
            version: 1,
            permit_id: nonce(),
            operation: if restore { "restore" } else { "update" },
            boot_id: proof.boot_id.clone(),
            cid_sha256: proof.cid_sha256.clone(),
            mbr_sha256: proof.mbr_sha256.clone(),
            backup_id: plan.record.id().into(),
            plan_sha256: sha.into(),
            ranges,
        })
    }
}

pub(super) enum Frame {
    Begin(Permit),
    Block {
        id: String,
        offset: u64,
        data: Vec<u8>,
    },
    Flush(String),
    End(String),
}
impl Frame {
    pub(super) fn send<R: BufRead, W: Write>(self, wire: &mut Wire<R, W>, seq: u64) -> Result<()> {
        let (op, id) = match &self {
            Self::Begin(p) => ("begin_write", &p.permit_id),
            Self::Block { id, .. } => ("write", id),
            Self::Flush(id) => ("flush", id),
            Self::End(id) => ("end_write", id),
        };
        let mut header = json!({"op":op,"seq":seq,"permit_id":id});
        let mut expected = header.clone();
        expected["ok"] = json!(true);
        let mut payload = &[][..];
        match &self {
            Self::Begin(p) => header["permit"] = json!(p),
            Self::Block { offset, data, .. } => {
                payload = data;
                let hash = hex::encode(Sha256::digest(data));
                for v in [&mut header, &mut expected] {
                    v["offset"] = json!(offset);
                    v["length"] = json!(data.len());
                    v["sha256"] = json!(hash);
                }
            }
            _ => {}
        }
        let ack: Value = wire.packet(header, payload)?;
        ensure!(
            ack == expected,
            "LINUX_RAM_ACK · {op} 未收到完整匹配的确认，禁止重试"
        );
        Ok(())
    }
}

trait Peer: Disk {
    fn recheck(&mut self, full: bool) -> Result<()>;
    fn send(&mut self, frame: Frame) -> Result<()>;
    fn disconnect(&mut self);
}
impl Peer for Device {
    fn recheck(&mut self, full: bool) -> Result<()> {
        ensure!(
            !self.read_only() && !self.lifetime.is_cancelled(),
            READ_ONLY_ERROR
        );
        if full || self.last.elapsed() >= Duration::from_secs(10) {
            self.check()?;
            self.last = Instant::now();
            Ok(())
        } else {
            ensure!(
                PartitionGrant::get(&self.app, &self.grant.port, &self.grant.product)
                    .map_err(anyhow::Error::msg)?
                    == self.grant,
                "A1 原端口授权已变化"
            );
            Ok(())
        }
    }
    fn send(&mut self, frame: Frame) -> Result<()> {
        ensure!(
            matches!(
                self.link.request(Request::Maintenance(frame))?,
                Response::Ack
            ),
            LOST
        );
        Ok(())
    }
    fn disconnect(&mut self) {
        let _ = self.link.request(Request::Disconnect);
    }
}

// No constructor is exposed to the IPC, station or MCP dispatcher.
struct Authorized<'a, P: Peer> {
    peer: &'a mut P,
    pending: Option<Permit>,
    id: String,
    ranges: Vec<Range>,
    index: usize,
    count: u64,
    hash: Sha256,
    armed: bool,
}
impl<'a, P: Peer> Authorized<'a, P> {
    fn new(peer: &'a mut P, permit: Permit) -> Self {
        Self {
            peer,
            id: permit.permit_id.clone(),
            ranges: permit.ranges.clone(),
            pending: Some(permit),
            index: 0,
            count: 0,
            hash: Sha256::new(),
            armed: false,
        }
    }
}
impl<P: Peer> Drop for Authorized<'_, P> {
    fn drop(&mut self) {
        if self.armed {
            self.peer.disconnect();
        }
    }
}
impl<P: Peer> Disk for Authorized<'_, P> {
    fn sectors(&mut self) -> Result<u64> {
        self.peer.sectors()
    }
    fn read(&mut self, lba: u64, b: &mut [u8]) -> Result<()> {
        self.peer.read(lba, b)
    }
    fn begin_writes(&mut self) -> Result<()> {
        self.peer.recheck(true)?;
        let permit = self.pending.take().context("批准已使用")?;
        self.armed = true;
        self.peer.send(Frame::Begin(permit))
    }
    fn write(&mut self, block: WriteBlock<'_>) -> Result<()> {
        let (lba, data) = block.checked()?;
        let range = self.ranges.get(self.index).context("写入超出批准范围")?;
        ensure!(
            self.armed
                && data.len() == BLOCK
                && lba * 512 == range.offset + self.count
                && self.count + BLOCK as u64 <= range.length,
            "LINUX_RAM_RANGE · 块越界、重复或顺序错误"
        );
        self.peer.recheck(false)?;
        self.peer.send(Frame::Block {
            id: self.id.clone(),
            offset: lba * 512,
            data: data.to_vec(),
        })?;
        self.hash.update(&*data);
        self.count += BLOCK as u64;
        Ok(())
    }
    fn flush_region(&mut self) -> Result<()> {
        let range = self.ranges.get(self.index).context("未批准的分区")?;
        ensure!(
            self.armed
                && self.count == range.length
                && hex::encode(self.hash.finalize_reset()) == range.sha256,
            "LINUX_RAM_DIGEST · 分区发送摘要不符"
        );
        self.peer.send(Frame::Flush(self.id.clone()))?;
        self.count = 0;
        self.index += 1;
        if self.index == self.ranges.len() {
            self.peer.send(Frame::End(self.id.clone()))?;
            self.armed = false;
        }
        self.peer.recheck(true)
    }
    fn finish_read(&mut self) -> Result<()> {
        ensure!(
            !self.armed && self.index == self.ranges.len(),
            "写窗口未关闭"
        );
        self.peer.recheck(true)
    }
}

pub(in crate::imager_emmc::partitions::mcp) fn execute(
    device: &mut Device,
    dir: &Path,
    plan: Plan,
    sha: &str,
    job: &mut Job,
    recheck: impl FnMut() -> Result<()>,
) -> Result<Record> {
    let permit = Permit::new(&device.proof, &plan, sha)?;
    let mut disk = Authorized::new(device, permit);
    // The engine validates every block again, journals before submission and
    // only calls begin_writes after all preflight checks have passed.
    engine::execute_checked(
        &mut disk,
        dir,
        plan,
        &mut |stage, done, total| job.progress(stage, done, total),
        recheck,
    )
}
