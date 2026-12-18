use super::*;

fn fixture() -> Result<Value> {
    scope(
        &json!({"port":"fake","physical":"location:pciroot(0)#pci(1400)#usbroot(0)#usb(8)",
        "product":"synthetic-A1","binding":"0:8"}),
        &json!({"cid_sha256":"a".repeat(64),"mbr_sha256":"b".repeat(64),"device":"/dev/mmcblk0",
            "serial_port":linux_ro::SERIAL_PORT,"boot_id":"discarded"}),
        &"c".repeat(64),
    )
}

impl Review {
    // The synthetic journal test uses a reduced p3. Never exposed to the binary or IPC.
    pub(in crate::imager_emmc::partitions::mcp) fn simulated(
        home: &Path,
        eligible: bool,
    ) -> Result<Self> {
        Ok(Self::lookup(
            home,
            if eligible { fixture()? } else { Value::Null },
        ))
    }
}

fn job() -> Value {
    json!({"job_id":"a1-simulation","plan_sha256":"d".repeat(64),
        "source_sha256":"e".repeat(64),"backup_id":"f".repeat(32)})
}
fn updated() -> Value {
    let hashes = json!({"boot":"1".repeat(64),"gap":"2".repeat(64),"p1":"3".repeat(64),"p2":"4".repeat(64),"p3":"5".repeat(64)});
    json!({"backup":{"hashes":hashes,"id":job()["backup_id"]},"journal":{
        "status":"UPDATED","touched":["p2","p1"],"verified":hashes}})
}

#[test]
#[cfg(feature = "a1-com117")]
fn com114_grant_is_never_treated_as_com117() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path();
    let current = fixture()?;
    assert_eq!(current["serial_port"], "COM117");
    let mut previous = current.clone();
    previous["serial_port"] = json!("COM114");
    let mut legacy = Review::lookup(home, previous);
    let mut audit = legacy.decision(true, &job())?;
    legacy.complete(&updated(), &mut audit, true);
    let before = inventory(home);
    assert_eq!(before["serial_port"], "COM114");
    assert_eq!(before["required_serial_port"], "COM117");
    let review = Review::lookup(home, current);
    assert_eq!(review.status()?["reason"], "scope_mismatch");
    assert_ne!(review.status()?["scope_sha256"], before["scope_sha256"]);
    assert!(review
        .require_grant(before["grant_id"].as_str().unwrap())
        .is_err());
    assert_eq!(inventory(home), before);
    Ok(())
}

#[test]
fn remembered_is_only_for_exact_device_route_signer_and_policy() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path();
    let lock = exclusive(home)?;
    assert!(exclusive(home).is_err());
    drop(lock);
    let scope = fixture()?;
    assert_eq!(
        scope["key_spki_sha256"],
        "8da8e2fd5055c7daf82e71b7b99c177c886a37478d540f7edb290546b1d21a55"
    );
    assert!(scope.get("boot_id").is_none());
    let mut first = Review::lookup(home, scope.clone());
    assert_eq!(first.status()?["reason"], "not_enrolled");
    let mut audit = first.decision(true, &job())?;
    assert_eq!(audit["mode"], "local_remember");
    assert!(load(home)?.is_none());
    first.complete(&updated(), &mut audit, true);
    assert_eq!(audit["saved"], true);
    let inventory_before = inventory(home);
    assert_eq!(inventory_before["stored"], true);
    assert_eq!(inventory_before["scope_sha256"], audit["scope_sha256"]);
    assert!(inventory_before.get("matched").is_none());
    let data = fs::read(home.join(FILE))?;
    assert!(!data.windows(64).any(|s| s == [b'a'; 64]));
    let mut second = Review::lookup(home, scope.clone());
    assert!(second.remembered());
    let next = second.decision(
        false,
        &json!({"job_id":"a1-different","source_sha256":"3".repeat(64),
        "plan_sha256":"7".repeat(64),"backup_id":"9".repeat(32)}),
    )?;
    assert_eq!(next["mode"], "remembered");
    assert_eq!(next["grant_id"], audit["grant_id"]);
    assert_eq!(next["original_job"], "a1-simulation");
    assert_ne!(next["source_sha256"], audit["source_sha256"]);
    assert_ne!(next["backup_id"], audit["backup_id"]);
    assert_eq!(next["scope_sha256"], audit["scope_sha256"]);
    second.recheck()?;
    for field in [
        "/schema",
        "/chip",
        "/transport",
        "/board",
        "/storage",
        "/device",
        "/sectors",
        "/serial_port",
        "/grant/port",
        "/grant/binding",
        "/grant/product",
        "/grant/physical",
        "/usb_chain/0",
        "/cid_sha256",
        "/mbr_sha256",
        "/identity",
        "/key_spki_sha256",
        "/policy/automatic_reboot",
        "/policy/required_backup",
        "/ranges/write/0/name",
        "/ranges/write/0/start",
        "/ranges/protect/2/name",
        "/ranges/verify",
        "/backup",
        "/readback",
    ] {
        let mut changed = scope.clone();
        *changed.pointer_mut(field).unwrap() = json!("different");
        let mismatch = Review::lookup(home, changed);
        assert_eq!(mismatch.status()?["reason"], "scope_mismatch", "{field}");
        assert!(!mismatch.remembered());
    }
    let mut recovery = Review::simulated(home, false)?;
    assert_eq!(recovery.decision(false, &job())?["mode"], "local_once");
    assert!(recovery.decision(true, &job()).is_err());
    revoke(home)?;
    assert_eq!(inventory(home)["stored"], false);
    assert!(second.recheck().is_err());
    assert!(!Review::lookup(home, scope.clone()).remembered());
    fs::write(home.join(FILE), b"malformed record")?;
    let mut corrupt = Review::lookup(home, scope);
    assert_eq!(corrupt.status()?["reason"], "invalid_record");
    assert!(!corrupt.remembered() && corrupt.decision(true, &job()).is_err());
    revoke(home)?;
    Ok(())
}

#[test]
fn one_shot_cancel_restore_or_incomplete_readback_never_persist() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path();
    let mut review = Review::simulated(home, true)?;
    let mut audit = review.decision(false, &job())?;
    assert_eq!(audit["mode"], "local_once");
    review.complete(&updated(), &mut audit, true);
    assert!(load(home)?.is_none());
    let mut audit = review.decision(true, &job())?;
    review.complete(&updated(), &mut audit, false);
    assert!(load(home)?.is_none());
    for field in [
        "/journal/status",
        "/journal/touched",
        "/journal/verified/p1",
        "/journal/verified/p2",
        "/journal/verified/boot",
        "/journal/verified/gap",
        "/journal/verified/p3",
        "/backup/hashes/p3",
        "/backup/id",
    ] {
        let mut invalid = updated();
        *invalid.pointer_mut(field).unwrap() = Value::Null;
        review.complete(&invalid, &mut audit, true);
        assert!(load(home)?.is_none(), "{field}");
    }
    Ok(())
}

#[test]
fn remote_inputs_cannot_set_or_revoke_authorization() {
    for extra in [
        "remember",
        "remember_requested",
        "approved",
        "grant_id",
        "revoke",
        "authorization",
    ] {
        assert!(serde_json::from_value::<WriteArgs>(json!({
            "plan_id":"p","plan_sha256":"sha","backup_id":"b", (extra):true}))
        .is_err());
        assert!(
            serde_json::from_value::<Inspect>(json!({"port":"a","product":"b",(extra):true}))
                .is_err()
        );
        assert!(serde_json::from_value::<Restore>(
            json!({"session_id":"s","backup_id":"b",(extra):true})
        )
        .is_err());
    }
}
