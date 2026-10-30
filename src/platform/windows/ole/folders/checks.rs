use super::*;
#[test]
fn local_folder_format_preserves_full_ids_and_never_advertises_physical_items() {
    let _sta = super::super::Apartment::new().unwrap();
    for group in [0, u64::MAX] {
        let ticket = FolderTicket {
            group,
            serial: 7,
            revision: 9,
        };
        let data = create(ticket).unwrap();
        assert!(supports(&data));
        assert_eq!(read(&data).unwrap(), ticket);
        assert!(!super::super::supports_paths(&data));
        assert!(!super::super::supports_items(&data));
        assert!(super::super::read_items(&data).is_err());
    }
}
#[test]
fn malformed_cross_process_and_unissued_folder_payloads_are_rejected() {
    let ticket = FolderTicket {
        group: 8,
        serial: 1,
        revision: 0,
    };
    let bytes = encode(ticket);
    assert_eq!(decode(&bytes).unwrap(), ticket);
    for length in 0..64 {
        if length != 32 {
            assert!(decode(&vec![0; length]).is_err());
        }
    }
    let mut wrong = bytes;
    wrong[0] = 0;
    assert!(decode(&wrong).is_err());
    wrong = bytes;
    wrong[4..8].copy_from_slice(&0u32.to_le_bytes());
    assert!(decode(&wrong).is_err());
    wrong = bytes;
    wrong[16..24].fill(0);
    assert!(decode(&wrong).is_err());
}
