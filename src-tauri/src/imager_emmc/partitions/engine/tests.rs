use super::*;
struct Sim {
    disk: File,
    sectors: u64,
    fail: Option<u64>,
    corrupt: Option<u64>,
    writes: Vec<u64>,
}
impl Sim {
    fn new(sectors: u64) -> Self {
        let disk = tempfile::tempfile().unwrap();
        disk.set_len(sectors * 512).unwrap();
        Self {
            disk,
            sectors,
            fail: None,
            corrupt: None,
            writes: vec![],
        }
    }
    fn put(&mut self, lba: u64, b: &[u8]) {
        self.disk.seek(SeekFrom::Start(lba * 512)).unwrap();
        self.disk.write_all(b).unwrap();
    }
}
impl Disk for Sim {
    fn sectors(&mut self) -> Result<u64> {
        Ok(self.sectors)
    }
    fn read(&mut self, lba: u64, b: &mut [u8]) -> Result<()> {
        self.disk.seek(SeekFrom::Start(lba * 512))?;
        self.disk.read_exact(b)?;
        Ok(())
    }
    fn write(&mut self, block: WriteBlock<'_>) -> Result<()> {
        let (lba, b) = block.checked()?;
        ensure!(self.fail != Some(lba), "模拟断连");
        self.writes.push(lba);
        if self.corrupt == Some(lba) {
            b[0] ^= 1;
        }
        self.put(lba, b);
        Ok(())
    }
}
pub(crate) fn mbr(sectors: u64) -> [u8; 512] {
    let mut m = [0; 512];
    m[510..].copy_from_slice(&[0x55, 0xaa]);
    m[440..444].copy_from_slice(b"OWRT");
    for (i, s) in [P1, P2, data(sectors)].iter().enumerate() {
        let o = 446 + 16 * i;
        m[o + 4] = 0x83;
        m[o + 8..o + 12].copy_from_slice(&(s.start as u32).to_le_bytes());
        m[o + 12..o + 16].copy_from_slice(&((s.end - s.start) as u32).to_le_bytes());
    }
    m
}

#[test]
fn loader_filler_never_becomes_an_export_or_recovery_record() -> Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path();
    let progress = &mut |_: &str, _, _| Ok(());
    let mut d = Sim::new(END + 4096);
    d.put(0, &mbr(d.sectors));
    let mut ext = [0; 2048];
    ext[1080..1082].copy_from_slice(&[0x53, 0xef]);
    ext[1120] = 0x40;
    ext[1128] = 1;
    ext[1144..1150].copy_from_slice(b"A1DATA");
    d.put(P1.start, &ext);
    d.put(P2.start, b"hsqs");
    d.put(END, &ext);
    let info = inspect(&mut d)?;
    assert!(info.compatible);
    let id = info.identity();
    for (n, start) in [P1.start, P2.start, END].into_iter().enumerate() {
        let mut old = [0; 2048];
        d.read(start, &mut old)?;
        d.put(start, &[0xcc; 2048]);
        let error = format!("{:#}", inspect(&mut d).unwrap_err());
        assert!(
            error.contains("ROCKUSB_READ_FILL")
                && error.contains(&format!("p{}", n + 1))
                && error.contains(&start.to_string()),
            "{error}"
        );
        assert!(export(&mut d, dir, &id, 1, progress).is_err());
        assert!(snapshot(&mut d, dir, "2:8", &id, None, progress).is_err());
        d.put(start, &old);
    }
    // Acknowledged filler can start after a normal superblock, in a later transfer.
    d.put(P1.start + 1028, &[0xcc; 2048]);
    assert!(inspect(&mut d)?.compatible);
    let e = export(&mut d, dir, &id, 1, progress).err().unwrap();
    assert!(format!("{e:#}").contains("ROCKUSB_READ_FILL"));
    let e = snapshot(&mut d, dir, "2:8", &id, None, progress)
        .err()
        .unwrap();
    assert!(format!("{e:#}").contains("ROCKUSB_READ_FILL"));
    assert!(d.writes.is_empty());
    assert_eq!(fs::read_dir(dir)?.count(), 0);
    reject_fill(0, &[0; 4096])?;
    reject_fill(0, &[0xff; 4096])?;
    Ok(())
}

#[test]
fn ab1_never_accepts_single_slot_plans_or_restores() -> Result<()> {
    struct Ab1([u8; 512]);
    impl Disk for Ab1 {
        fn sectors(&mut self) -> Result<u64> {
            Ok(122_142_720)
        }
        fn read(&mut self, lba: u64, buf: &mut [u8]) -> Result<()> {
            if lba == 0 {
                buf.copy_from_slice(&self.0);
            } else {
                buf.fill(0);
            }
            Ok(())
        }
        fn write(&mut self, _: WriteBlock<'_>) -> Result<()> {
            panic!("AB1 cannot use the single-slot writer");
        }
    }
    let mut sector = mbr(122_142_720);
    sector[474..478].copy_from_slice(&2_031_616u32.to_le_bytes());
    sector.copy_within(462..478, 494);
    sector[502..506].copy_from_slice(&2_293_760u32.to_le_bytes());
    let mut d = Ab1(sector);
    let table = inspect(&mut d)?;
    assert!(!table.compatible && !table.a1_layout && table.reason.contains("AB1"));
    let root = tempfile::tempdir()?;
    let identity = table.identity();
    assert!(check_update(&mut d, root.path(), &identity)
        .unwrap_err()
        .to_string()
        .contains("AB1"));
    let restore = Action::Restore { id: "old".into() };
    let result = prepare(
        &mut d,
        root.path(),
        "2:8",
        &identity,
        restore,
        &mut |_, _, _| Ok(()),
    );
    assert!(result.err().unwrap().to_string().contains("AB1"));
    assert_eq!(fs::read_dir(root.path())?.count(), 0);
    Ok(())
}

#[test]
fn rejects_bad_geometry_and_arbitrary_ranges() {
    let m = mbr(122142720);
    assert!(table::layout(&m, 122142720, false).is_ok());
    for i in [440, 450, 454, 458, 466, 470, 474, 482, 486, 490, 494, 510] {
        let mut bad = m;
        bad[i] ^= 1;
        assert!(table::layout(&bad, 122142720, false).is_err());
    }
    assert!(table::layout(&m, END, false).is_err());
    assert!(table::layout(&m, END, true).is_err());
    for (s, lba, n) in [
        (BOOT, 0, 512),
        (GAP, GAP.start, 512),
        (P1, P1.start - 1, 512),
        (P2, P2.start, 513),
        (P1, P1.end - 1, 1024),
        (P2, END, 512),
        (P2, u64::MAX, 512),
    ] {
        assert!(WriteBlock {
            region: s,
            lba,
            b: &mut vec![0; n]
        }
        .checked()
        .is_err());
    }
    assert!(serde_json::from_str::<Action>(
        r#"{"action":"update","path":"file","selection":"both","lba":0}"#
    )
    .is_err());
}

#[test]
fn gpt_requires_matching_headers_arrays_and_crcs() {
    let mut d = Sim::new(100);
    let mut m = [0; 512];
    m[510..].copy_from_slice(&[0x55, 0xaa]);
    m[450] = 0xee;
    m[454] = 1;
    m[458] = 99;
    d.put(0, &m);
    let mut e = [0; 512];
    e[0] = 1;
    e[16] = 2;
    e[32] = 10;
    e[40] = 50;
    for (here, other, array) in [(1, 99, 2), (99, 1, 98)] {
        let mut h = [0; 512];
        h[..8].copy_from_slice(b"EFI PART");
        h[10] = 1;
        h[12] = 92;
        h[24] = here;
        h[32] = other;
        h[40] = 3;
        h[48] = 97;
        h[72] = array;
        h[80] = 4;
        h[84] = 128;
        h[88..92].copy_from_slice(&crc32fast::hash(&e).to_le_bytes());
        let crc = crc32fast::hash(&h[..92]);
        h[16..20].copy_from_slice(&crc.to_le_bytes());
        d.put(here as u64, &h);
        d.put(array as u64, &e);
    }
    let t = inspect(&mut d).unwrap();
    assert_eq!(t.scheme, "GPT");
    assert!(!t.compatible);
    let dir = tempfile::tempdir().unwrap();
    let id = t.identity();
    let progress = &mut |_: &str, _, _| Ok(());
    let part = export(&mut d, dir.path(), &id, 1, progress).unwrap();
    assert_eq!(part.bytes, 41 * 512);
    assert_eq!(hash(&fs::read(part.path).unwrap()), part.sha256);
    assert!(export(&mut d, dir.path(), &id, 2, progress).is_err());
    assert!(export(&mut d, dir.path(), "different-device", 1, progress).is_err());
    d.put(98, &[9]);
    assert!(inspect(&mut d).is_err());
    d.put(98, &e);
    d.put(1, &[9]);
    assert!(inspect(&mut d).is_err());
    assert!(d.writes.is_empty());
}

pub(crate) fn fixture() -> (PathBuf, PathBuf, PathBuf) {
    let root = PathBuf::from(std::env::var_os("LYNX_A1_FIXTURE").expect("set LYNX_A1_FIXTURE"));
    let image = root.join("firmware/dshanpi-a1-25.12.6-docker-test.img");
    (root, image.clone(), image.with_extension("img.gz"))
}

#[test]
#[ignore = "A1 signed test firmware, synthetic p3 and temporary exports"]
fn offline_verified_partition_exports() -> Result<()> {
    let (_, raw, _) = fixture();
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let progress = &mut |_: &str, _, _| Ok(());
    let mut staged = image::stage(&raw, root, progress)?;
    let mut d = Sim::new(END + 4096);
    staged.file.rewind()?;
    std::io::copy(&mut staged.file, &mut d.disk)?;
    d.put(0, &mbr(d.sectors));
    let mut ext = [0; 2048];
    ext[1080..1082].copy_from_slice(&[0x53, 0xef]);
    ext[1120] = 0x40;
    ext[1128] = 1;
    ext[1144..1150].copy_from_slice(b"A1DATA");
    d.put(END, &ext);
    let table = inspect(&mut d)?;
    assert!(table.compatible, "{}", table.reason);
    for (partition, span) in [(1, P1), (2, P2)] {
        let result = export(&mut d, root, &table.identity(), partition, progress)?;
        assert_eq!(result.bytes, span.bytes());
        assert_eq!(result.sha256, staged.hashes[span.name]);
        assert_eq!(fs::metadata(result.path)?.len(), span.bytes());
    }
    assert!(d.writes.is_empty());
    assert!(records(root)?.is_empty());
    Ok(())
}

#[test]
#[ignore = "requires the external A1 signed fixture"]
fn signed_images() -> Result<()> {
    let (dir, raw, gz) = fixture();
    let m = fs::read(dir.join("evidence/mbr.bin"))?;
    assert_eq!(
        hash(&m),
        "39c04239bd61f66b303b17815fb6b97ff048210cff4788615d7067608ce12181"
    );
    table::layout(&m, 122142720, false)?;
    let root = tempfile::tempdir()?;
    let sha = "f887c1e7be3db9dd4b5d5925bb0b586d2c77664436f3132aeadc037db4d63dc2";
    let invalid = root.path().join("bad.img.gz");
    let manifest = dir.join("firmware/a1-layout.json");
    let sig = dir.join("firmware/a1-layout.json.sig");
    fs::copy(&manifest, root.path().join("a1-layout.json"))?;
    fs::write(root.path().join("a1-layout.json.sig"), [0; 64])?;
    fs::write(&invalid, b"bad")?;
    let progress = &mut |_: &str, _, _| Ok(());
    let err = image::stage(&invalid, root.path(), progress).unwrap_err();
    assert!(format!("{err:#}").contains("签名不可信"));
    fs::copy(sig, root.path().join("a1-layout.json.sig"))?;
    assert!(image::stage(&invalid, root.path(), progress).is_err());
    fs::copy(&gz, &invalid)?;
    OpenOptions::new()
        .append(true)
        .open(&invalid)?
        .write_all(b"trailing")?;
    assert!(image::stage(&invalid, root.path(), progress).is_err());
    for path in [raw, gz] {
        let src = image::stage(&path, root.path(), &mut |_, _, _| Ok(()))?;
        assert_eq!(src.sha, sha);
        image::recheck(&src, progress)?;
    }
    Ok(())
}

#[test]
#[ignore = "A1 offline update and recovery, needs external fixture and temporary disk space"]
fn offline_update_and_recovery() -> Result<()> {
    let (_, raw, gz) = fixture();
    let root = tempfile::tempdir()?;
    let root = root.path();
    // Real p1/p2 sizes and boundaries. Short p3 keeps fault injection affordable.
    let total = END + 32768;
    let mut sim = Sim::new(total);
    let mut src = File::open(raw)?;
    sim.put(0, &mbr(total));
    let mut p1 = vec![0; P1.bytes() as usize];
    src.seek(SeekFrom::Start(P1.start * 512))?;
    src.read_exact(&mut p1)?;
    image::dtb(&p1, None)?;
    let offset = p1
        .windows(17)
        .position(|v| v == b"100ask,dshanpi-a1")
        .unwrap();
    p1[offset] ^= 1;
    assert!(image::dtb(&p1, None).is_err());
    p1[offset] ^= 1;
    p1[0] = 0x78;
    sim.put(P1.start, &p1);
    sim.put(P2.start, b"hsqs-previous-config");
    sim.put(P2.end - 1, &[0xf4; 512]);
    let mut sb = [0; 512];
    sb[56..58].copy_from_slice(&[0x53, 0xef]);
    sb[96] = 0x40;
    sb[104] = 9;
    sb[120..126].copy_from_slice(b"A1DATA");
    sim.put(END + 2, &sb);
    for (i, lba) in [P1.start - 1, GAP.start, GAP.end - 1, END, total - 1]
        .iter()
        .enumerate()
    {
        sim.put(*lba, &[i as u8 + 1; 512]);
    }
    let info = inspect(&mut sim)?;
    assert!(info.compatible, "{}", info.reason);
    let identity = info.identity();
    let progress = &mut |_: &str, _, _| Ok(());
    // Revoking the station grant during preflight must not create even a partial write.
    let staged = stage_update(&mut sim, root, &identity, &gz, Selection::Both, progress)?;
    let plan = snapshot(&mut sim, root, "1:9.2", &identity, Some(staged), progress)?;
    let blocked_id = plan.record.id().to_owned();
    let denied = execute_checked(&mut sim, root, plan, progress, || bail!("revoked"));
    assert_eq!(denied.unwrap_err().to_string(), "revoked");
    assert!(sim.writes.is_empty());
    assert_eq!(open_record(root, &blocked_id)?.journal.status, "BACKED_UP");
    for (selection, fail, corrupt) in [
        (Selection::Both, Some(P2.start + 1024), None),
        (Selection::Both, None, Some(P2.start)),
        (Selection::Both, Some(P1.start + 1024), None),
        (Selection::Both, None, None),
        (Selection::P1, None, None),
        (Selection::P2, None, None),
    ] {
        sim.writes.clear();
        let before = records(root)?.len();
        let staged = stage_update(&mut sim, root, &identity, &gz, selection, progress)?;
        let preview = staged.preview();
        assert_eq!(
            preview["ranges"]["write"][0]["name"],
            selection.writes()[0].name
        );
        assert_eq!(records(root)?.len(), before);
        assert!(sim.writes.is_empty());
        let plan = snapshot(&mut sim, root, "1:9.2", &identity, Some(staged), progress)?;
        assert_eq!(preview["ranges"], plan.ranges()?);
        assert_eq!(preview["source_sha256"], plan.source_sha256);
        assert!(sim.writes.is_empty());
        let id = plan.record.backup.id.clone();
        let original = plan.record.backup.hashes.clone();
        sim.fail = fail;
        sim.corrupt = corrupt;
        let r = execute(&mut sim, root, plan, progress);
        if fail.is_some() || corrupt.is_some() {
            assert!(r.unwrap_err().to_string().contains("NEEDS_RECOVERY"));
            assert_eq!(open_record(root, &id)?.journal.status, "NEEDS_RECOVERY");
            if corrupt.is_some() || fail == Some(P2.start + 1024) {
                assert!(sim.writes.iter().all(|v| *v >= P2.start));
            }
        } else {
            let state = r?.journal;
            assert_eq!(state.status, "UPDATED");
            for s in selection.writes() {
                assert_ne!(state.verified[s.name], original[s.name]);
            }
            if selection != Selection::P1 {
                assert_eq!(sector(&mut sim, END - 1)?, [0; 512]);
            }
        }
        assert_eq!(sim.writes[0], selection.writes()[0].start);
        sim.fail = None;
        sim.corrupt = None;
        assert!(prepare(
            &mut sim,
            root,
            "1:9.3",
            &identity,
            Action::Restore { id: id.clone() },
            progress
        )
        .is_err());
        let restore = prepare(
            &mut sim,
            root,
            "1:9.2",
            &identity,
            Action::Restore { id },
            progress,
        )?;
        let after = execute(&mut sim, root, restore, progress)?;
        assert_eq!(after.journal.status, "RESTORED");
        assert_eq!(after.journal.verified, original);
        eprintln!("verified {selection:?} disconnect={fail:?} corruption={corrupt:?}, rollback matched all regions");
    }
    Ok(())
}

// Exercise every p3 sector at the real geometry without allocating a 58 GiB file.
#[test]
#[ignore = "full 56.12 GiB SHA-256 pass over synthetic sectors at real A1 geometry"]
fn full_size_data_hash() -> Result<()> {
    struct Data {
        next: u64,
        last: u64,
    }
    impl Disk for Data {
        fn sectors(&mut self) -> Result<u64> {
            Ok(self.last)
        }
        fn read(&mut self, lba: u64, b: &mut [u8]) -> Result<()> {
            assert_eq!(lba, self.next);
            assert!(lba >= END && b.len() % 512 == 0);
            self.next += b.len() as u64 / 512;
            assert!(self.next <= self.last);
            // scan uses a zero-filled reusable buffer. Set only distinct boundary sentinels.
            b[0] = if lba == END { 0x51 } else { 0 };
            if self.next == self.last {
                *b.last_mut().unwrap() = 0x99;
            }
            Ok(())
        }
        fn write(&mut self, _: WriteBlock<'_>) -> Result<()> {
            panic!("p3 must be read-only")
        }
    }
    let mut d = Data {
        next: END,
        last: 122142720,
    };
    let span = data(d.last);
    let mut bytes = 0;
    let sha = disk_hash(&mut d, span, &mut |_, done, total| {
        assert_eq!(total, 117686272 * 512_u64);
        assert!(done > bytes);
        bytes = done;
        Ok(())
    })?;
    assert_eq!(d.next, d.last);
    assert_eq!(bytes, span.bytes());
    // Independent Python hashlib digest of 0x51 || zeroes || 0x99.
    assert_eq!(
        sha,
        "eaacb5a92d7db6a4fc9f02b9d3a9c9ecac4c5f868643f131c68787150f63769e"
    );
    Ok(())
}
