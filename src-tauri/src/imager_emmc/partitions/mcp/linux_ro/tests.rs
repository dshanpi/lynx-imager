use super::*;
use std::io::Cursor;

pub(super) fn sample() -> Value {
    json!({"challenge":"test","board":"DshanPi-A1","chip":"RK3576","serial_port":SERIAL_PORT,
        "boot_id":"c8f377b4-7654-4fa7-aa9d-b371a4cee81c","cid_sha256":"1".repeat(64),
        "mbr_sha256":hex::encode(Sha256::digest([0u8;512])),"device":"/dev/mmcblk0",
        "sector_size":512,"sectors":SECTORS,"read_only":true,"no_rw_mounts":true,"p3_unmounted":true,"no_swap":true})
}
fn pinned() -> Proof {
    serde_json::from_value::<Proof>(sample())
        .unwrap()
        .validate("test", None, false)
        .unwrap()
}
#[test]
fn pairing_rejects_reboots_geometry_and_unsafe_state() {
    let original = pinned();
    for (field, bad) in [
        ("board", json!("Other")),
        ("chip", json!("RK3568")),
        ("serial_port", json!("COM115")),
        ("boot_id", json!("38f377b4-7654-4fa7-aa9d-b371a4cee81c")),
        ("cid_sha256", json!("2".repeat(64))),
        ("mbr_sha256", json!("3".repeat(64))),
        ("device", json!("/dev/mmcblk1")),
        ("challenge", json!("stale")),
        ("sector_size", json!(4096)),
        ("sectors", json!(SECTORS + 1)),
        ("read_only", json!(false)),
        ("no_rw_mounts", json!(false)),
        ("p3_unmounted", json!(false)),
        ("no_swap", json!(false)),
    ] {
        let mut v = sample();
        v[field] = bad;
        let proof = serde_json::from_value::<Proof>(v).unwrap();
        assert!(
            proof.validate("test", Some(&original), false).is_err(),
            "{field}"
        );
    }
}
fn read(mut header: Value, body: &[u8], offset: u64, length: usize) -> Result<Vec<u8>> {
    let mut h =
        json!({"seq":1,"offset":offset,"length":length,"sha256":hex::encode(Sha256::digest(body))});
    h.as_object_mut()
        .unwrap()
        .append(header.as_object_mut().unwrap());
    let mut data = format!("{h}\n").into_bytes();
    data.extend(body);
    let mut wire = Wire {
        reader: Cursor::new(data),
        writer: Vec::new(),
        seq: 0,
        pinned: Some(pinned()),
        ram: false,
    };
    let Response::Bytes(b) = wire.exchange(Request::Read { offset, length })? else {
        panic!()
    };
    Ok(b)
}
#[test]
fn binary_range_and_integrity() {
    let block = vec![0u8; 512 * 1024];
    assert_eq!(read(json!({}), &block, 0, block.len()).unwrap(), block);
    assert!(read(
        json!({}),
        &block,
        SECTORS * 512 - block.len() as u64,
        block.len()
    )
    .is_ok());
    for header in [
        json!({"length":512}),
        json!({"offset":512}),
        json!({"seq":2}),
        json!({"sha256":"wrong"}),
        json!({"op":"write"}),
    ] {
        assert!(read(header, &block, 0, block.len()).is_err());
    }
    for (offset, length) in [
        (0, 0),
        (0, 513),
        (1, 512),
        (u64::MAX - 511, 512),
        (SECTORS * 512, 512),
        (0, MAX + 512),
    ] {
        assert!(read(json!({}), &block, offset, length).is_err());
    }
    assert!(read(json!({}), &block[..511], 512, 512)
        .unwrap_err()
        .to_string()
        .contains("SHORT_READ"));
    assert!(read(json!({}), &[1; 512], 0, 512)
        .unwrap_err()
        .to_string()
        .contains("MBR"));
    let mut corrupted = block;
    corrupted[8192..10240].fill(0xcc);
    assert!(read(json!({}), &corrupted, 0, corrupted.len())
        .unwrap_err()
        .to_string()
        .contains("FILL"));
}
#[test]
fn bad_pipe_cannot_be_reused() {
    let link = Link::start(Cursor::new(vec![b'x'; 4097]), Vec::new(), false).unwrap();
    assert!(link.attest().is_err());
    assert!(link.failed.load(Ordering::Acquire));
    assert!(link.attest().is_err());
}
