use super::*;
use crate::model::find_model;

/// Synthetic image with the same header layout as the real `02e6` firmware.
fn synthetic(ilm: u32, dlm: u32) -> Vec<u8> {
    let mut v = Vec::new();
    v.extend_from_slice(&ilm.to_le_bytes());
    v.extend_from_slice(&dlm.to_le_bytes());
    v.extend_from_slice(&1u16.to_le_bytes());
    v.extend_from_slice(&0x0203u16.to_le_bytes());
    v.extend_from_slice(&[0; 4]);
    v.extend_from_slice(b"201509162123____");
    v.extend((0..ilm).map(|i| i as u8));
    v.extend((0..dlm).map(|i| 0x80 | i as u8));
    v
}

#[test]
fn parses_valid_image() {
    let data = synthetic(10, 6);
    let fw = Firmware::parse(&data).unwrap();
    assert_eq!(fw.header().ilm_len, 10);
    assert_eq!(fw.header().dlm_len, 6);
    assert_eq!(fw.header().build_version, 1);
    assert_eq!(fw.header().fw_version, 0x0203);
    assert_eq!(fw.header().total_len(), 48);
    assert_eq!(fw.header().build_time_str().to_string(), "201509162123____");
    assert_eq!(fw.ilm(), &data[32..42]);
    assert_eq!(fw.dlm(), &data[42..48]);
}

#[test]
fn real_02e6_sizes_are_consistent() {
    // ILM 60 856 + DLM 9 120 + 32 = 70 008 bytes (PROTOCOL.md §2).
    let fw_data = synthetic(60_856, 9_120);
    let fw = Firmware::parse(&fw_data).unwrap();
    assert_eq!(fw.header().total_len(), 70_008);
}

#[test]
fn published_firmware_matches_its_model_only() {
    let data = synthetic(4, 4);
    let h = *Firmware::parse(&data).unwrap().header();
    let m02e6 = find_model(0x045e, 0x02e6).unwrap();
    assert!(h.is_published_for(m02e6));
    for pid in [0x02fe, 0x02f9, 0x091e] {
        assert!(!h.is_published_for(find_model(0x045e, pid).unwrap()));
    }
}

#[test]
fn published_builds_are_distinct() {
    use crate::model::MODELS;
    for (i, a) in MODELS.iter().enumerate() {
        assert_eq!(a.firmware_build.len(), 16);
        for b in &MODELS[i + 1..] {
            assert_ne!(a.firmware_build, b.firmware_build);
        }
    }
}

#[test]
fn rejects_short_file() {
    assert!(matches!(
        Firmware::parse(&[0; 31]),
        Err(FirmwareError::TooShort { len: 31 })
    ));
}

#[test]
fn rejects_size_mismatch() {
    let mut data = synthetic(10, 6);
    data.push(0);
    assert!(matches!(
        Firmware::parse(&data),
        Err(FirmwareError::SizeMismatch {
            expected: 48,
            actual: 49
        })
    ));
    data.truncate(40);
    assert!(matches!(
        Firmware::parse(&data),
        Err(FirmwareError::SizeMismatch { .. })
    ));
}

#[test]
fn huge_header_lengths_do_not_panic() {
    let mut data = synthetic(0, 0);
    data[0..4].copy_from_slice(&u32::MAX.to_le_bytes());
    data[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(Firmware::parse(&data).is_err());
}

#[test]
fn search_order() {
    let m = find_model(0x045e, 0x02e6).unwrap();
    let p = search_paths(m, Some(Path::new("/tmp/fw.bin")));
    let p: Vec<_> = p.iter().map(|p| p.to_str().unwrap()).collect();
    assert_eq!(
        p,
        [
            "/tmp/fw.bin",
            "/usr/local/lib/firmware/xdongle/xdongle_02e6.bin",
            "/usr/lib/firmware/xdongle/xdongle_02e6.bin",
            "/lib/firmware/xone_dongle_02e6.bin",
            "/lib/firmware/xow_dongle.bin",
        ]
    );
    let m = find_model(0x045e, 0x02f9).unwrap();
    let p = search_paths(m, None);
    assert_eq!(p.len(), 3);
    assert!(!p.iter().any(|p| p.ends_with("xow_dongle.bin")));
}

#[test]
fn load_reads_and_validates() {
    let dir = std::env::temp_dir().join(format!("xdongle-fw-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let good = dir.join("good.bin");
    let bad = dir.join("bad.bin");
    std::fs::write(&good, synthetic(4, 4)).unwrap();
    std::fs::write(&bad, [0u8; 8]).unwrap();
    assert_eq!(load(&good).unwrap().len(), 40);
    assert!(matches!(load(&bad), Err(FirmwareError::TooShort { .. })));
    assert!(matches!(
        load(&dir.join("missing.bin")),
        Err(FirmwareError::Io { .. })
    ));
    let candidates = vec![dir.join("missing.bin"), good.clone()];
    assert_eq!(find_existing(&candidates), Some(good.as_path()));
    std::fs::remove_dir_all(&dir).unwrap();
}
