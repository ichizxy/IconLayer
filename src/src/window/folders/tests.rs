use super::*;
use crate::{AppResult, fixture};
use std::{fs, thread};

fn ticket(path: &Path) -> (Arc<Value>, Root) {
    let value = Arc::new(Value {
        bytes: AtomicU64::new(PENDING),
        active: AtomicBool::new(true),
    });
    let job = Job {
        path: path.to_owned(),
        stamp: snapshot::stamp(path.as_os_str()).unwrap(),
        result: Arc::downgrade(&value),
    };
    (value, Root::new(job))
}

#[test]
fn journal_restart_reuses_unchanged_directories_after_offline_deep_writes() -> AppResult<()> {
    crate::session::isolate();
    let base = fixture::fresh_dir("folder-journal")?;
    let path = base.join("files");
    let deep = path.join("nested/branch");
    fs::create_dir_all(&deep).unwrap();
    let leaf = deep.join("项目.bin");
    fs::write(&leaf, [7; 15]).unwrap();
    for i in 0..20 {
        let dir = path.join(format!("clean-{i}"));
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("value"), [1; 4]).unwrap();
    }
    let run = |expected| {
        let mut cache = Cache::open(Some(base.clone()));
        let (_v, mut root) = ticket(&path);
        root.update(&mut cache).unwrap();
        assert_eq!(root.tree.total, expected);
        root.save(&mut cache);
        cache.flush();
        (root.cursor.is_some(), root.tree.enumerated)
    };
    let (journal, scanned) = run(95);
    assert_eq!(scanned, 23);
    let (_, warm) = run(95);
    fs::write(&leaf, [0; 70]).unwrap();
    let (_, changed) = run(150);
    if journal {
        assert_eq!(warm, 0);
        assert_eq!(changed, 3);
    }
    fs::rename(&leaf, path.join("moved")).unwrap();
    run(150);
    fs::remove_file(path.join("moved")).unwrap();
    run(80);
    eprintln!("journal={journal} initial={scanned} clean={warm} deep_change={changed}");
    Ok(())
}

#[test]
fn watcher_coalesces_nested_updates_and_does_not_follow_a_replacement() -> AppResult<()> {
    crate::session::isolate();
    let base = fixture::fresh_dir("folder-watch")?;
    let path = base.join("root");
    let deep = path.join("a/b/c");
    fs::create_dir_all(&deep).unwrap();
    let leaf = deep.join("a.txt");
    fs::write(&leaf, [0; 39]).unwrap();
    let (v, mut root) = ticket(&path);
    let mut cache = Cache::default();
    root.update(&mut cache).unwrap();
    assert!(root.watch.is_some());
    assert_eq!(root.tree.total, 39);
    let until = |root: &mut Root, cache: &mut Cache, n: u64| {
        let deadline = Instant::now() + Duration::from_secs(4);
        while v.bytes.load(Relaxed) != n {
            root.update(cache).unwrap();
            assert!(
                Instant::now() < deadline,
                "expected {n}, got {}",
                v.bytes.load(Relaxed)
            );
            thread::sleep(Duration::from_millis(15));
        }
    };
    let before = root.tree.enumerated;
    fs::write(&leaf, [1; 104]).unwrap();
    until(&mut root, &mut cache, 104);
    assert_eq!(root.tree.enumerated - before, 1);
    fs::write(&leaf, [3; 111]).unwrap();
    until(&mut root, &mut cache, 111);
    assert_eq!(root.tree.enumerated - before, 1);
    fs::write(&leaf, [1; 104]).unwrap();
    until(&mut root, &mut cache, 104);
    fs::create_dir(path.join("new")).unwrap();
    fs::write(path.join("new/v"), [0; 9]).unwrap();
    until(&mut root, &mut cache, 113);
    fs::rename(path.join("new"), base.join("removed")).unwrap();
    until(&mut root, &mut cache, 104);
    fs::rename(&path, base.join("old")).unwrap();
    fs::create_dir(&path).unwrap();
    assert!(!root.job.valid());
    Ok(())
}

#[test]
fn fragmented_tree_index_is_directory_sized_and_iterative() -> AppResult<()> {
    crate::session::isolate();
    let base = fixture::fresh_dir("folder-dense")?;
    let path = base.join("files");
    let deep = path.join("d/".repeat(160));
    fs::create_dir_all(&deep).unwrap();
    for i in 0..2048 {
        fs::write(deep.join(format!("f{i}")), [7; 3]).unwrap();
    }
    let (_v, mut root) = ticket(&path);
    let mut cache = Cache::open(Some(base.clone()));
    root.update(&mut cache).unwrap();
    assert_eq!(root.tree.total, 2048 * 3);
    assert_eq!(root.tree.nodes.len(), 161);
    root.save(&mut cache);
    cache.flush();
    if root.cursor.is_some() {
        let bytes = fs::metadata(base.join("IconLayer/folder-sizes.bin"))
            .unwrap()
            .len();
        assert_eq!(bytes, 9 + 44 + 20 * 161);
    }
    Ok(())
}
