use super::{capsule::Package, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const SECTORS: u32 = 122_142_720;
// Disk order differs from partition number order. The raw banks are outside p2/p4.
const TABLE: [[u32; 2]; 4] = [
    [65_536, 131_072],
    [262_144, 2_031_616],
    [4_456_448, SECTORS - 4_456_448],
    [2_293_760, 2_031_616],
];

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Parts {
    p1: [u32; 2],
    p2: [u32; 2],
    p3: [u32; 2],
    p4: [u32; 2],
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Observation {
    board: String,
    chip: String,
    serial: String,
    baud: u32,
    device: String,
    sector_size: u32,
    sectors: u32,
    cid_sha256: String,
    boot_id: String,
    #[serde(skip_serializing)]
    mbr_hex: String,
    partitions: Parts,
    status: String,
    health: String,
    data_ready: bool,
    authorized: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    data_uuid_sha256: Option<String>,
}

fn digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        && s.bytes().any(|b| b != b'0')
}
fn boot_uuid(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
        && s.bytes().any(|b| b != b'0' && b != b'-')
}

fn validate_mbr(s: &str, sys: &Parts) -> Result<String> {
    if s.len() != 1024 || !s.is_ascii() {
        return Err("AB1_MBR");
    }
    let mut buf = [0u8; 512];
    for (i, v) in buf.iter_mut().enumerate() {
        *v = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).map_err(|_| "AB1_MBR")?;
    }
    if &buf[440..444] != b"OWRT" || buf[510..] != [0x55, 0xaa] {
        return Err("AB1_MBR");
    }
    for (row, [start, len]) in buf[446..510].chunks_exact(16).zip(TABLE) {
        if !matches!(row[0], 0 | 0x80)
            || row[4] != 0x83
            || row[8..12] != start.to_le_bytes()
            || row[12..16] != len.to_le_bytes()
        {
            return Err("AB1_LAYOUT");
        }
    }
    if [sys.p1, sys.p2, sys.p3, sys.p4] != TABLE {
        return Err("AB1_SYSFS_MISMATCH");
    }
    Ok(format!("{:x}", Sha256::digest(buf)))
}

fn valid_com(serial: &str) -> bool {
    serial.strip_prefix("COM").is_some_and(|n| {
        n.len() <= 4
            && !n.starts_with('0')
            && n.bytes().all(|v| v.is_ascii_digit())
            && matches!(n.parse::<u16>(), Ok(1..=4096))
    })
}

pub fn parse(raw: &[u8]) -> Result<Value> {
    let o: Observation = serde_json::from_slice(raw).map_err(|_| "AB1_STATUS_SCHEMA")?;
    if o.board != "100ask,dshanpi-a1"
        || o.chip != "RK3576"
        || !valid_com(&o.serial)
        || o.baud != 1_500_000
        || o.device != "mmcblk0"
        || o.sector_size != 512
        || o.sectors != SECTORS
        || !digest(&o.cid_sha256)
        || !boot_uuid(&o.boot_id)
        || o.data_uuid_sha256.as_deref().is_some_and(|s| !digest(s))
    {
        return Err("AB1_IDENTITY");
    }
    let hash = validate_mbr(&o.mbr_hex, &o.partitions)?;
    let fields: Vec<_> = o.status.split_ascii_whitespace().collect();
    let [current @ ("A" | "B"), confirmed @ ("A" | "B"), once @ ("0" | "1" | "-1")] =
        fields.as_slice()
    else {
        return Err("AB1_SLOT_STATUS");
    };
    if o.status.lines().count() != 1
        || o.health.is_empty()
        || o.health.len() > 32
        || !o
            .health
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
    {
        return Err("AB1_SLOT_STATUS");
    }
    let standby = if *current == "A" { "B" } else { "A" };
    let pending = match *once {
        "0" => Some("A"),
        "1" => Some("B"),
        _ => None,
    };
    let mut report = json!(o);
    report["layout"] = json!("AB1");
    report["mbr_sha256"] = json!(hash);
    report["current"] = json!(current);
    report["confirmed"] = json!(confirmed);
    report["standby"] = json!(standby);
    report["pending"] = json!(pending);
    report["trial_running"] = json!(current != confirmed);
    report["slots"] = json!({
        "A":{"root":"p2","bank_start_mib":2112},
        "B":{"root":"p4","bank_start_mib":2144}
    });
    report["blocked_by"] = json!(require_ready(&report).err());
    Ok(report)
}

pub fn require_ready(s: &Value) -> Result<()> {
    if s["authorized"] != true {
        return Err("AB1_NOT_AUTHORIZED");
    }
    if !s["pending"].is_null() || s["current"] != s["confirmed"] {
        return Err("AB1_TRIAL_OUTSTANDING");
    }
    if s["health"] != "healthy" || s["data_ready"] != true {
        return Err("AB1_NOT_READY");
    }
    Ok(())
}

pub fn plan(s: Value, package: Package) -> Value {
    let target = &s["standby"];
    let mut expected = json!({
        "target":target,"sha256":package.sha256,"payload":package.manifest.payload,
        "version":package.manifest.version,"size":package.size
    });
    for key in [
        "serial",
        "baud",
        "cid_sha256",
        "boot_id",
        "mbr_sha256",
        "current",
        "confirmed",
        "data_uuid_sha256",
    ] {
        if let Some(value) = s.get(key) {
            expected[key] = value.clone();
        }
    }
    json!({
        "protocol":1,"status":s,"expected":expected,"package":package,
        "target":target,"root":s["slots"][target.as_str().unwrap()]["root"],
        "bank_start_mib":s["slots"][target.as_str().unwrap()]["bank_start_mib"],
        "preserve":["MBR","p1","p3",s["slots"][s["current"].as_str().unwrap()]["root"]],
        "trial_once":true, "board_verified":false
    })
}
