//! Replay the device contract in memory. Never call rusb or enumerate the host.
use super::super::Bulk;
use super::*;

#[derive(Default)]
struct Replay {
    headers: Arc<Mutex<Vec<[u8; 31]>>>,
    data: bool,
    capabilities: Option<[u8; 8]>,
    residue_on: Option<u8>,
    short_status: bool,
    wrong_medium: bool,
    zero_capacity: bool,
    bad_tag: bool,
    short: bool,
    padded: bool,
    fill: bool,
}

impl Bulk for Replay {
    fn name(&self) -> &'static str {
        "mock"
    }
    fn send(&mut self, b: &[u8]) -> Reply<usize> {
        assert_eq!(b.len(), 31);
        assert_eq!(&b[..4], b"USBC");
        assert_eq!(b[12], 0x80);
        assert!(matches!(b[15], 0 | 0x2b | 0x1a | 0xaa | 0x14));
        self.data = b[15] != 0;
        self.headers.lock().unwrap().push(b.try_into().unwrap());
        Ok(b.len())
    }
    fn receive(&mut self, b: &mut [u8]) -> Reply<usize> {
        let h = *self.headers.lock().unwrap().last().unwrap();
        b.fill(0);
        if !std::mem::take(&mut self.data) {
            assert_eq!(b.len(), 13);
            b[..4].copy_from_slice(b"USBS");
            b[4..8].copy_from_slice(&h[4..8]);
            if self.residue_on == Some(h[15]) {
                b[8..12].copy_from_slice(&0x0600_0000u32.to_le_bytes());
            }
            if self.bad_tag {
                b[7] ^= 1;
            }
            return Ok(if self.short_status { 12 } else { b.len() });
        }
        let len = u32::from_le_bytes(h[8..12].try_into().unwrap()) as usize;
        assert_eq!(h[14], if h[15] == 0x14 { 10 } else { 6 });
        match h[15] {
            0x2b => b[0] = if self.wrong_medium { 3 } else { 2 },
            0x1a => {
                assert_eq!(len, 11);
                if !self.zero_capacity {
                    b[..4].copy_from_slice(&122142720u32.to_le_bytes());
                }
                return Ok(if self.padded { 512 } else { 11 });
            }
            0xaa => b.copy_from_slice(&self.capabilities.unwrap_or([8, 0, 0, 0, 0, 0, 0, 0])),
            0x14 => {
                assert_eq!(
                    u16::from_be_bytes(h[22..24].try_into().unwrap()) as usize * 512,
                    len
                );
                let start = u32::from_be_bytes(h[17..21].try_into().unwrap());
                if self.short {
                    return Ok(len - 1);
                }
                match start {
                    0 => {
                        b[510..].copy_from_slice(&[0x55, 0xaa]);
                        b[440..444].copy_from_slice(b"OWRT");
                        for (i, (start, count)) in [
                            (65536u32, 131072u32),
                            (262144, 4194304),
                            (4456448, 117686272),
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            let offset = 446 + 16 * i;
                            b[offset + 4] = 0x83;
                            b[offset + 8..offset + 12].copy_from_slice(&start.to_le_bytes());
                            b[offset + 12..offset + 16].copy_from_slice(&count.to_le_bytes());
                        }
                    }
                    _ if self.fill => b.fill(0xcc),
                    65536 | 4456448 => {
                        b[1080..1082].copy_from_slice(&[0x53, 0xef]);
                        b[1120] = 0x40;
                        b[1128] = 1;
                        b[1144..1150].copy_from_slice(b"A1DATA");
                    }
                    262144 => b[..4].copy_from_slice(b"hsqs"),
                    _ => {}
                }
            }
            _ => unreachable!(),
        }
        assert_eq!(b.len(), len);
        Ok(len)
    }
}

#[test]
fn validated_loader_inspects_both_flashinfo_sizes_and_blocks_mutation() {
    for padded in [false, true] {
        let io = Replay {
            padded,
            residue_on: padded.then_some(0),
            ..Default::default()
        };
        let log = io.headers.clone();
        let mut loader = Loader::new(io, Access::ReadOnly);
        let table = engine::inspect(&mut loader).unwrap();
        assert!(table.compatible);
        assert_eq!(table.sectors, 122142720);
        assert!(loader.command(0x15, 65536, 1, &mut [0; 512]).is_err());
        assert!(loader.command(0x25, 65536, 1, &mut []).is_err());
        assert!(loader.command(0xff, 0, 0, &mut []).is_err());
        loader.read(90000, &mut vec![0; 65536 + 512]).unwrap();
        let cmds = log.lock().unwrap();
        assert_eq!(
            cmds.iter().map(|b| b[15]).collect::<Vec<_>>(),
            [0, 0x2b, 0x1a, 0xaa, 0x14, 0x14, 0x14, 0x14, 0x14, 0x14]
        );
        assert_eq!(cmds[9][17..21], 90128u32.to_be_bytes());
    }
}

#[test]
fn disabled_and_synthetic_success_cannot_supply_a_session() {
    for disabled in [true, false] {
        let io = Replay {
            capabilities: disabled.then_some([7, 0, 0, 0, 0, 0, 0, 0]),
            fill: true,
            ..Default::default()
        };
        let log = io.headers.clone();
        let mut loader = Loader::new(io, Access::ReadOnly);
        let err = format!("{:#}", engine::inspect(&mut loader).unwrap_err());
        if disabled {
            assert!(err.contains("ROCKUSB_READ_LBA_DISABLED"), "{err}");
            assert_eq!(log.lock().unwrap().len(), 4);
        } else {
            assert!(
                err.contains("ROCKUSB_READ_FILL") && err.contains("65536"),
                "{err}"
            );
            assert_eq!(log.lock().unwrap().len(), 6);
        }
    }
}

#[test]
fn a1_uboot_and_ram_ready_reach_the_read_lba_gate_before_any_sector_read() {
    // 2026-12-16 retest on the A1. Both Loaders report the same CSW residue.
    for second in [0x7f, 0x17] {
        let io = Replay {
            capabilities: Some([0x15, second, 0, 0, 0, 0, 0, 0]),
            residue_on: Some(0),
            ..Default::default()
        };
        let log = io.headers.clone();
        let mut loader = Loader::new(io, Access::ReadOnly);
        let err = format!("{:#}", engine::inspect(&mut loader).unwrap_err());
        assert!(err.contains("ROCKUSB_READ_LBA_DISABLED"), "{err}");
        assert!(err.contains(&format!("15 {second:02X}")), "{err}");
        let cmds = log.lock().unwrap();
        assert_eq!(
            cmds.iter().map(|c| c[15]).collect::<Vec<_>>(),
            [0, 0x2b, 0x1a, 0xaa]
        );
    }
}

#[test]
fn a1_ready_never_waives_media_capacity_or_data_csw_checks() {
    for (wrong_medium, zero_capacity, count) in [(true, false, 2), (false, true, 3)] {
        let io = Replay {
            residue_on: Some(0),
            wrong_medium,
            zero_capacity,
            ..Default::default()
        };
        let log = io.headers.clone();
        let mut loader = Loader::new(io, Access::ReadOnly);
        let err = format!("{:#}", engine::inspect(&mut loader).unwrap_err());
        assert!(err.contains("ROCKUSB_MEDIA"), "{err}");
        assert_eq!(log.lock().unwrap().len(), count);
    }
    for opcode in [0x2b, 0x1a, 0xaa, 0x14] {
        let io = Replay {
            residue_on: Some(opcode),
            ..Default::default()
        };
        let mut loader = Loader::new(io, Access::ReadOnly);
        let err = format!("{:#}", engine::inspect(&mut loader).unwrap_err());
        assert!(
            err.contains("0x06000000") && err.contains(&format!("0x{opcode:02X}")),
            "{err}"
        );
        assert!(loader.failed);
    }
    for bad_tag in [false, true] {
        let io = Replay {
            residue_on: Some(0),
            bad_tag,
            short_status: !bad_tag,
            ..Default::default()
        };
        let mut loader = Loader::new(io, Access::ReadOnly);
        assert!(loader
            .handshake()
            .unwrap_err()
            .contains("ROCKUSB_NOT_READY"));
        assert!(loader.failed);
    }
}

#[test]
fn unknown_mode_or_incomplete_transfer_invalidates_the_same_handle() {
    for short in [true, false] {
        let io = Replay {
            short,
            bad_tag: !short,
            ..Default::default()
        };
        let log = io.headers.clone();
        let mut loader = Loader::new(io, Access::ReadOnly);
        let err = format!("{:#}", engine::inspect(&mut loader).unwrap_err());
        assert!(
            err.contains(if short {
                "传输不完整"
            } else {
                "ROCKUSB_NOT_READY"
            }),
            "{err}"
        );
        let n = log.lock().unwrap().len();
        assert!(loader.handshake().unwrap_err().contains("DISCONNECTED"));
        assert_eq!(log.lock().unwrap().len(), n);
    }
}
