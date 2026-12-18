use super::*;
use std::io::{Cursor, Seek, SeekFrom};
fn proof() -> Proof {
    let mut p = super::super::tests::sample();
    p["ram_root"] = json!(true);
    p["read_only"] = json!(false);
    serde_json::from_value(p).unwrap()
}
#[test]
fn no_capability_upgrade_or_changed_boot() {
    let p = proof();
    assert!(p.clone().validate("test", None, false).is_err());
    let pinned = p.clone().validate("test", None, true).unwrap();
    let mut bad = p.clone();
    bad.ram_root = None;
    assert!(bad.validate("test", None, true).is_err());
    let mut bad = p.clone();
    bad.read_only = true;
    assert!(bad.validate("test", Some(&pinned), true).is_err());
    let mut bad = p;
    bad.boot_id = "d8f377b4-7654-4fa7-aa9d-b371a4cee81c".into();
    assert!(bad.validate("test", Some(&pinned), true).is_err());
}

#[cfg(feature = "a1-com117")]
#[test]
fn com117_proof_is_required_even_before_first_pin() {
    for ro in [false, true] {
        let mut p = proof();
        p.read_only = ro;
        assert_eq!(p.serial_port, "COM117");
        assert!(p.clone().validate("test", None, true).is_ok());
        for name in ["COM114", "COM118", "", "COM117 "] {
            p.serial_port = name.into();
            assert!(p.clone().validate("test", None, true).is_err());
        }
    }
}
#[test]
fn ack_must_match_each_field() {
    let ack = json!({"op":"write","seq":9,"ok":true,"permit_id":"id","offset":134217728,
        "length":BLOCK,"sha256":hex::encode(Sha256::digest(vec![5;BLOCK]))});
    for k in ack
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .chain([""])
    {
        let mut v = ack.clone();
        if !k.is_empty() {
            v[k] = Value::Null;
        }
        let mut wire = Wire {
            reader: Cursor::new(format!("{v}\n")),
            writer: vec![],
            seq: 8,
            pinned: Some(proof()),
            ram: true,
        };
        let result = wire.exchange(Request::Maintenance(Frame::Block {
            id: "id".into(),
            offset: 134217728,
            data: vec![5; BLOCK],
        }));
        assert_eq!(result.is_ok(), k.is_empty(), "{k}");
    }
}

#[test]
#[ignore = "Python 3.10+ and synthetic in-memory private pipe only"]
fn r4_python_binary_pipe_interop() -> Result<()> {
    use std::{
        os::windows::process::CommandExt,
        process::{Command, Stdio},
    };
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/imager/linux_ram_test.py");
    let mut child = Command::new("python")
        .args(["-B", "-u"])
        .arg(script)
        .arg("--memory-peer")
        .arg(super::super::SERIAL_PORT)
        .creation_flags(0x08000000)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let pipe = Link::start(
        BufReader::new(child.stdout.take().unwrap()),
        child.stdin.take().unwrap(),
        true,
    )?;
    let p = pipe.attest()?;
    let data = vec![0x56; BLOCK];
    let id = nonce();
    let ranges: Vec<_> = [("p2", 134217728u64, 4096u64), ("p1", 33554432, 128)]
        .into_iter()
        .map(|(partition, offset, n)| {
            let mut h = Sha256::new();
            for _ in 0..n {
                h.update(&data);
            }
            Range {
                partition,
                offset,
                length: n * BLOCK as u64,
                sha256: hex::encode(h.finalize()),
            }
        })
        .collect();
    let permit = Permit {
        version: 1,
        permit_id: id.clone(),
        operation: "update",
        boot_id: p.boot_id,
        cid_sha256: p.cid_sha256,
        mbr_sha256: p.mbr_sha256,
        backup_id: nonce(),
        plan_sha256: "e".repeat(64),
        ranges: ranges.clone(),
    };
    let send = |f| -> Result<()> {
        ensure!(
            matches!(pipe.request(Request::Maintenance(f))?, Response::Ack),
            "missing ack"
        );
        Ok(())
    };
    send(Frame::Begin(permit))?;
    for r in ranges {
        let offsets = || (r.offset..r.offset + r.length).step_by(BLOCK);
        for offset in offsets() {
            send(Frame::Block {
                id: id.clone(),
                offset,
                data: data.clone(),
            })?;
        }
        send(Frame::Flush(id.clone()))?;
        if r.partition == "p1" {
            send(Frame::End(id.clone()))?;
        }
        pipe.attest()?;
        let mut h = Sha256::new();
        for offset in offsets() {
            let Response::Bytes(b) = pipe.request(Request::Read {
                offset,
                length: BLOCK,
            })?
            else {
                bail!("not bytes")
            };
            h.update(b);
        }
        assert_eq!(hex::encode(h.finalize()), r.sha256);
        eprintln!(
            "{}: {} bytes sent, synced, read and hashed through Rust and Python",
            r.partition, r.length
        );
    }
    drop(pipe);
    assert!(child.wait()?.success());
    Ok(())
}

struct Offline {
    file: File,
    total: u64,
    fail: bool,
    dropped: bool,
    starts: Vec<u64>,
    flushes: usize,
    ended: bool,
}
impl Offline {
    fn new(file: File, total: u64, fail: bool) -> Self {
        Self {
            file,
            total,
            fail,
            dropped: false,
            starts: vec![],
            flushes: 0,
            ended: false,
        }
    }
    fn put(&mut self, lba: u64, data: &[u8]) -> Result<()> {
        self.file.seek(SeekFrom::Start(lba * 512))?;
        self.file.write_all(data)?;
        Ok(())
    }
}
impl Disk for Offline {
    fn sectors(&mut self) -> Result<u64> {
        Ok(self.total)
    }
    fn read(&mut self, lba: u64, b: &mut [u8]) -> Result<()> {
        self.file.seek(SeekFrom::Start(lba * 512))?;
        self.file.read_exact(b)?;
        Ok(())
    }
    fn write(&mut self, _: WriteBlock<'_>) -> Result<()> {
        panic!("no unscoped writes")
    }
}
impl Peer for Offline {
    fn recheck(&mut self, _: bool) -> Result<()> {
        ensure!(!self.dropped, "closed");
        Ok(())
    }
    fn send(&mut self, f: Frame) -> Result<()> {
        match f {
            Frame::Begin(p) => {
                assert_eq!(p.ranges[0].partition, "p2");
                assert_eq!(p.ranges[0].offset, 134217728);
                assert_eq!(p.ranges[0].length, 2147483648);
                if p.ranges.len() == 2 {
                    assert_eq!(p.ranges[1].partition, "p1");
                }
            }
            Frame::Block { offset, data, .. } => {
                let lba = offset / 512;
                assert!((262144..4456448).contains(&lba) || (65536..196608).contains(&lba));
                if lba == 262144 || lba == 65536 {
                    self.starts.push(lba);
                }
                if self.fail && lba == 262144 + 1024 {
                    bail!("deliberate link loss");
                }
                self.put(lba, &data)?;
            }
            Frame::Flush(_) => {
                self.file.sync_all()?;
                self.flushes += 1;
            }
            Frame::End(_) => self.ended = true,
        }
        Ok(())
    }
    fn disconnect(&mut self) {
        self.dropped = true;
    }
}

#[test]
#[ignore = "offline only, signed fixture and temporary synthetic disk"]
fn r4_scoped_update_interruption_and_cold_restore() -> Result<()> {
    let (_, raw, gz) = engine::tests::fixture();
    let root = tempfile::tempdir()?;
    let dir = root.path();
    let total = 4456448 + 32768;
    let mut disk = Offline::new(tempfile::tempfile()?, total, false);
    disk.file.set_len(total * 512)?;
    disk.put(0, &engine::tests::mbr(total))?;
    let mut src = File::open(&raw)?;
    src.seek(SeekFrom::Start(65536 * 512))?;
    disk.file.seek(SeekFrom::Start(65536 * 512))?;
    std::io::copy(&mut src.take(67108864), &mut disk.file)?;
    disk.put(65536, b"previous-p1")?;
    disk.put(262144, b"hsqs-previous-config")?;
    disk.put(4456447, &[74; 512])?;
    let mut sb = [0; 512];
    sb[56..58].copy_from_slice(&[0x53, 0xef]);
    sb[96] = 0x40;
    sb[104] = 9;
    sb[120..126].copy_from_slice(b"A1DATA");
    disk.put(4456450, &sb)?;
    for lba in [65535, 196608, 262143, 4456448, total - 1] {
        disk.put(lba, &[38; 512])?;
    }
    let table = engine::inspect(&mut disk)?;
    assert!(table.compatible && table.valid_data_partition());
    let identity = table.identity();
    let key = &format!(
        "linux-ram:{}:synthetic-cid:synthetic-authorization",
        super::super::SERIAL_PORT
    );
    let mut progress = |_: &str, _, _| Ok(());
    let mut p = proof();
    p.mbr_sha256 = hex::encode(Sha256::digest(engine::tests::mbr(total)));
    let sha = "a".repeat(64);
    let mut cases = vec![(true, raw.clone()), (false, gz)];
    #[cfg(feature = "a1-remembered-upgrades")]
    cases.push((false, raw));
    for (iteration, (fail, path)) in cases.into_iter().enumerate() {
        disk = Offline::new(disk.file.try_clone()?, total, fail);
        let plan = engine::prepare(
            &mut disk,
            dir,
            key,
            &identity,
            Action::Update {
                path,
                selection: Selection::Both,
            },
            &mut progress,
        )?;
        let original = json!(plan.record)["backup"]["hashes"].clone();
        assert_eq!(original.as_object().unwrap().len(), 5);
        let id = plan.record.id().to_owned();
        let mut ro = p.clone();
        ro.read_only = true;
        assert!(Permit::new(&ro, &plan, &sha).is_err());
        let permit = Permit::new(&p, &plan, &sha)?;
        #[cfg(feature = "a1-remembered-upgrades")]
        let (review, mut audit) = {
            let eligible = plan.signed_full_update(key, &identity, total);
            assert!(eligible && !plan.signed_full_update("other", &identity, total));
            assert!(!plan.signed_full_update(key, &identity, total + 1));
            let mut r = authorization::Review::simulated(dir, eligible)?;
            assert_eq!(r.remembered(), iteration == 2);
            let a = r.decision(
                iteration != 2,
                &json!({"job_id":format!("a1-simulation{iteration}"),
                "backup_id":id,"plan_sha256":sha,"source_sha256":json!(plan)["source_sha256"]}),
            )?;
            eprintln!("R5 synthetic update {iteration} decision {}", a["mode"]);
            (r, a)
        };
        let result = engine::execute_checked(
            &mut Authorized::new(&mut disk, permit),
            dir,
            plan,
            &mut progress,
            || {
                #[cfg(feature = "a1-remembered-upgrades")]
                review.recheck()?;
                Ok(())
            },
        );
        if fail {
            assert!(result.unwrap_err().to_string().contains("NEEDS_RECOVERY"));
            assert!(disk.dropped && !disk.ended && disk.flushes == 0);
            assert_eq!(disk.starts, [262144]);
            assert_eq!(
                json!(engine::open_record(dir, &id)?)["journal"]["touched"],
                json!(["p2"])
            );
            eprintln!("Injected disconnect: NEEDS_RECOVERY, only p2 touched");
        } else {
            let state = json!(result?);
            assert_eq!(state["journal"]["status"], "UPDATED");
            #[cfg(feature = "a1-remembered-upgrades")]
            {
                review.complete(&state, &mut audit, true);
                if iteration == 1 {
                    assert_eq!(audit["saved"], true);
                } else {
                    assert_eq!(audit["mode"], "remembered");
                }
            }
            assert_eq!(disk.starts, [262144, 65536]);
            assert_eq!(disk.flushes, 2);
            assert!(disk.ended && !disk.dropped);
            for k in ["p1", "p2"] {
                assert_ne!(state["journal"]["verified"][k], original[k]);
            }
            for k in ["boot", "gap", "p3"] {
                assert_eq!(state["journal"]["verified"][k], original[k]);
            }
            eprintln!("Updated signed candidate: p2, sync, readback, p1, sync, readback, all guards verified");
        }
        disk = Offline::new(disk.file.try_clone()?, total, false);
        p.boot_id.replace_range(..1, if fail { "1" } else { "2" });
        let action = || Action::Restore { id: id.clone() };
        assert!(engine::prepare(
            &mut disk,
            dir,
            "different-grant",
            &identity,
            action(),
            &mut progress
        )
        .is_err());
        let plan = engine::prepare(&mut disk, dir, key, &identity, action(), &mut progress)?;
        #[cfg(feature = "a1-remembered-upgrades")]
        {
            let eligible = plan.signed_full_update(key, &identity, total);
            assert!(!eligible);
            let mut r = authorization::Review::simulated(dir, eligible)?;
            assert!(!r.remembered() && r.decision(true, &json!({})).is_err());
        }
        let permit = Permit::new(&p, &plan, &sha)?;
        assert_eq!(permit.operation, "restore");
        assert_eq!(permit.ranges.len(), if fail { 1 } else { 2 });
        let restored = engine::execute_checked(
            &mut Authorized::new(&mut disk, permit),
            dir,
            plan,
            &mut progress,
            || Ok(()),
        )?;
        let state = json!(restored);
        assert_eq!(state["journal"]["status"], "RESTORED");
        assert_eq!(state["journal"]["verified"], original);
        assert!(disk.ended && !disk.dropped);
        assert_eq!(disk.flushes, if fail { 1 } else { 2 });
        eprintln!(
            "Reopened journal and restored {:?}, all five original hashes matched",
            disk.starts
        );
    }
    Ok(())
}
