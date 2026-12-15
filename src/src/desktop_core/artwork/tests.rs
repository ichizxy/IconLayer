use super::*;

fn key(identity: &[u8], leaf: &[u8]) -> ObjectKey {
    ObjectKey {
        identity: identity.to_vec(),
        leaf: leaf.to_vec(),
    }
}

#[test]
fn golden_v1_reads_opaque_bytes_and_v2_writes_sorted_sibling_and_namespace_records() {
    // Fixed input and output, including independently calculated checksums.
    const OLD: &[u8] = b"IconLayer icons 1\n\
        \x02\0\0\0\x90\0\x02\0\0\0A\0\x03\0\0\0\xff\0\x07\
        \xa0\x9f\x0e\xf9";
    const CURRENT: &[u8] = b"IconLayer icons 2\n\
        \x02\0\0\0\x90\0\x02\0\0\0A\0\x03\0\0\0\xff\0\x07\
        \x02\0\0\0\x90\0\x02\0\0\0B\0\0\0\0\0\
        \x01\0\0\0\xfe\0\0\0\0\x02\0\0\0\x01\0\
        \x10\x5e\x4e\xc4";
    let mut entries = decode::<&[u8]>(OLD).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[&key(b"\x90\0", b"A\0")], Some(&b"\xff\0\x07"[..]));
    entries.insert(key(b"\xfe", b""), Some(b"\x01\0"));
    entries.insert(key(b"\x90\0", b"B\0"), None);
    assert_eq!(encode(&entries).unwrap(), CURRENT);
    assert_eq!(decode::<&[u8]>(CURRENT).unwrap(), entries);
}

// Construct invalid or boundary-size inputs without going through encode.
fn append(out: &mut Vec<u8>, key: &ObjectKey, payload: &[u8]) {
    for field in [&key.identity[..], &key.leaf, payload] {
        out.extend((field.len() as u32).to_le_bytes());
        out.extend(field);
    }
}

fn seal(mut body: Vec<u8>) -> Vec<u8> {
    body.extend(crc32fast::hash(&body).to_le_bytes());
    body
}

#[test]
fn reject_unknown_versions_invalid_keys_and_ambiguous_empty_payloads() {
    for (version, id, leaf, image) in [
        (1, "x", "A", ""),
        (2, "x", "", ""),
        (2, "", "A", "image"),
        (3, "x", "A", "image"),
    ] {
        let mut body = format!("IconLayer icons {version}\n").into_bytes();
        append(
            &mut body,
            &key(id.as_bytes(), leaf.as_bytes()),
            image.as_bytes(),
        );
        assert_eq!(decode::<&[u8]>(&seal(body)).unwrap_err(), INVALID);
    }
    let named = key(b"x", b"A");
    let mut body = b"IconLayer icons 2\n".to_vec();
    append(&mut body, &named, &[]);
    assert_eq!(decode::<&[u8]>(&seal(body.clone())).unwrap()[&named], None);
    append(&mut body, &named, b"duplicate");
    assert_eq!(decode::<&[u8]>(&seal(body)).unwrap_err(), INVALID);
    // An empty Some cannot be round-tripped as a default reservation.
    assert_eq!(
        encode(&Entries::from([(named, Some(b""))])).unwrap_err(),
        INVALID
    );
}

#[test]
fn reject_broken_checksum_truncation_and_extra_bytes() {
    let mut body = b"IconLayer icons 2\n".to_vec();
    let start = body.len();
    append(&mut body, &key(b"id", b"leaf"), b"image");
    let mut damaged = seal(body.clone());
    damaged[start + 4] ^= 1;
    assert_eq!(decode::<&[u8]>(&damaged).unwrap_err(), INVALID);
    for end in start + 1..body.len() {
        assert_eq!(
            decode::<&[u8]>(&seal(body[..end].to_vec())).unwrap_err(),
            INVALID
        );
    }
    body.push(0);
    assert_eq!(decode::<&[u8]>(&seal(body)).unwrap_err(), INVALID);
}

#[test]
fn each_field_has_an_independent_read_and_write_limit() {
    for (i, l, p, valid) in [
        (4096, 1024, 512 << 10, true),
        (4097, 1, 1, false),
        (1, 1025, 1, false),
        (1, 1, (512 << 10) + 1, false),
    ] {
        let key = key(&vec![1; i], &vec![2; l]);
        let payload = vec![3; p];
        let mut body = b"IconLayer icons 2\n".to_vec();
        append(&mut body, &key, &payload);
        let record = seal(body);
        let entries = Entries::from([(key, Some(payload.as_slice()))]);
        assert!(!full(&entries), "cleanup cannot cure a field limit");
        if valid {
            assert_eq!(decode::<&[u8]>(&record).unwrap(), entries);
            assert_eq!(encode(&entries).unwrap(), record);
        } else {
            assert_eq!(decode::<&[u8]>(&record).unwrap_err(), INVALID);
            assert!(encode(&entries).is_err());
        }
    }
}

#[test]
fn default_names_count_toward_the_record_limit() {
    let mut body = b"IconLayer icons 2\n".to_vec();
    let mut entries = Entries::new();
    for n in 0..8192u32 {
        let k = key(b"id", &n.to_le_bytes());
        append(&mut body, &k, &[]);
        entries.insert(k, None);
    }
    assert!(!full(&entries));
    assert_eq!(decode::<&[u8]>(&seal(body.clone())).unwrap(), entries);
    let extra = key(b"id", b"next");
    append(&mut body, &extra, b"image");
    entries.insert(extra, Some(&b"image"[..]));
    assert!(full(&entries));
    assert!(encode(&entries).is_err());
    assert_eq!(decode::<&[u8]>(&seal(body)).unwrap_err(), INVALID);
}

#[test]
fn total_bytes_include_header_field_lengths_and_checksum() {
    assert_eq!(LIMIT, 64 << 20);
    let mut body = Vec::with_capacity(LIMIT + 1);
    body.extend(b"IconLayer icons 2\n");
    let block = vec![1; 512 << 10];
    let mut entries = Entries::new();
    for n in 0..127u8 {
        let k = key(&[n], &[]);
        append(&mut body, &k, &block);
        entries.insert(k, Some(block.as_slice()));
    }
    let end = body.len();
    let last = key(&[127], &[]);
    let remaining = LIMIT - end - 3 * 4 - 1 - 4;
    for extra in [0, 1] {
        body.truncate(end);
        let payload = &block[..remaining + extra];
        append(&mut body, &last, payload);
        body = seal(body);
        entries.insert(last.clone(), Some(payload));
        assert_eq!(body.len(), LIMIT + extra);
        assert_eq!(full(&entries), extra != 0);
        assert_eq!(decode::<&[u8]>(&body).is_ok(), extra == 0);
    }
    assert_eq!(encode(&entries).unwrap_err(), "自定义图标已达到容量上限");
}

#[test]
fn exact_default_prevents_leaks_and_a_unique_rename_can_lose_its_binding() {
    let [a, b, c, d] = [b"A", b"B", b"C", b"D"].map(|leaf| key(b"id", leaf));
    let entries = Entries::from([(a.clone(), Some(1)), (b.clone(), None)]);
    let replacement = key(b"other", b"A");
    let rows = [
        None,
        Some(c.clone()),
        Some(replacement.clone()),
        Some(b.clone()),
    ];
    let unique = Bindings::new(&entries, rows);
    assert_eq!(unique.key(1), Some(&a));
    assert_eq!(unique.key(2), None);
    assert_eq!(unique.key(3), Some(&b));
    let moved_away = Bindings::new(&entries, [Some(b.clone())]);
    assert_eq!(moved_away.key(0), Some(&b));
    let ambiguous = Bindings::new(&entries, [Some(c.clone())]);
    assert_eq!(ambiguous.key(0), None, "two old names");
    let added = Bindings::new(&entries, [b, replacement, c, d].map(Some));
    assert_eq!(added.key(2), None, "two new names");
    assert_eq!(added.key(3), None);
    let mut remap = HashMap::from([(1, 2), (2, 1), (3, 0)]);
    added.retain_unchanged(&unique, &mut remap);
    assert_eq!(remap, HashMap::from([(2, 1), (3, 0)]));
}

#[test]
fn edits_stage_only_siblings_and_restore_releases_only_the_last_reservation() {
    let [a, b, c, d] = [b"A", b"B", b"C", b"D"].map(|leaf| key(b"id", leaf));
    let other = key(b"unrelated", b"A");
    let entries = Entries::from([(other.clone(), Some(7))]);
    let edit = |entries: &Entries<i32>, x: &ObjectKey, y: &ObjectKey, value| {
        let rows = [Some(x.clone()), Some(other.clone()), None, Some(y.clone())];
        let bound = Bindings::new(entries, rows.clone());
        let (next, affected) = bound.prepare(entries, rows, 0, x.clone(), value);
        assert_eq!(affected, HashSet::from([0, 3]));
        assert_eq!(next[&other], Some(7));
        next
    };
    let first = edit(&entries, &a, &b, Some(1));
    assert_eq!(first[&b], None);
    let renamed = edit(&first, &a, &c, Some(2));
    assert_eq!(renamed[&c], None);
    assert!(!renamed.contains_key(&b));
    assert_eq!(first[&a], Some(1), "unpublished copy");
    let both = edit(&renamed, &c, &d, Some(3));
    assert_eq!(both[&d], Some(2));
    assert!(!both.contains_key(&a));
    let one = edit(&both, &c, &d, None);
    assert_eq!(one[&c], None);
    assert_eq!(one[&d], Some(2));
    assert_eq!(edit(&one, &d, &c, None), entries);
}
