#[cfg(test)]
mod tests {
    use super::super::*;
    #[test]
    fn cida_offsets_lengths_overlaps_and_empty_children_are_rejected() {
        // One empty Desktop parent and one opaque two-byte child plus terminator.
        let mut valid = Vec::new();
        for word in [1u32, 12, 14] {
            valid.extend(word.to_le_bytes());
        }
        valid.extend([0, 0, 2, 0, 0, 0]);
        assert_eq!(parse_cida(&valid).unwrap().len(), 2);
        for end in 0..valid.len() {
            assert!(parse_cida(&valid[..end]).is_err());
        }
        for (at, value) in [(0, 0), (0, 8193), (4, 0), (4, u32::MAX), (8, 12), (8, 16)] {
            let mut bad = valid.clone();
            bad[at..at + 4].copy_from_slice(&value.to_le_bytes());
            assert!(parse_cida(&bad).is_err());
        }
        for size in [1u16, u16::MAX] {
            let mut bad = valid.clone();
            bad[14..16].copy_from_slice(&size.to_le_bytes());
            assert!(parse_cida(&bad).is_err());
        }
    }
    #[test]
    fn file_only_and_virtual_mixed_data_roundtrip_without_losing_members() {
        let _ole = crate::platform::windows::ole::Apartment::new().unwrap();
        let path =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("test/fixtures/sample-desktop/计划.txt");
        let computer = ItemTarget::Shell("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}".into());
        for targets in [
            vec![ItemTarget::FileSystem(path.clone())],
            vec![computer.clone()],
            vec![computer, ItemTarget::FileSystem(path)],
        ] {
            let data = item_data(&targets).unwrap();
            assert!(supports_items(&data));
            assert_eq!(read_items(&data).unwrap(), targets);
        }
    }
    #[test]
    fn complete_cida_takes_priority_over_a_partial_file_format() {
        let _ole = crate::platform::windows::ole::Apartment::new().unwrap();
        let path =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("test/fixtures/sample-desktop/计划.txt");
        let mixed = vec![
            ItemTarget::Shell("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}".into()),
            ItemTarget::FileSystem(path.clone()),
        ];
        let source = item_data(&mixed).unwrap();
        let both = file_data(&[path]).unwrap();
        unsafe {
            let mut medium = Medium(source.GetData(&format().unwrap()).unwrap());
            both.SetData(&format().unwrap(), &medium.0, true).unwrap();
            medium.0 = STGMEDIUM::default();
        }
        assert!(supports_paths(&both));
        assert_eq!(read_items(&both).unwrap(), mixed);
        attach(&both, &format().unwrap(), &[0; 12]).unwrap();
        assert!(read_items(&both).is_err()); // Never fall back and silently lose the Shell item.
    }
    #[test]
    fn explorer_style_parent_and_relative_child_roundtrip() {
        let _ole = crate::platform::windows::ole::Apartment::new().unwrap();
        let path =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("test/fixtures/sample-desktop/计划.txt");
        let parent =
            parse_target(&ItemTarget::FileSystem(path.parent().unwrap().to_owned())).unwrap();
        let child = parse_target(&ItemTarget::FileSystem(path.clone())).unwrap();
        let data: IDataObject = unsafe {
            SHCreateDataObject(
                Some(parent.0),
                Some(&[ILFindLastID(child.0).cast_const()]),
                None,
            )
            .unwrap()
        };
        assert_eq!(read_items(&data).unwrap(), [ItemTarget::FileSystem(path)]);
    }
}
