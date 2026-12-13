//! Two *same-format* RCs. Contend only for this run's generated layout.lock.
//! No screen/client capture, menu, activation, or global input.
use super::*;
use std::{
    thread,
    time::{Duration, Instant},
};
use windows::Win32::UI::{
    Input::KeyboardAndMouse::{VK_DOWN, VK_HOME},
    WindowsAndMessaging::{WM_KEYDOWN, WM_KEYUP, WM_MOUSEWHEEL},
};

const OLD: &str = "rc-20261213-a1";
const NEW: &str = "rc-20261213-a2";
const MODE: Mode = MODES[0];
const BUSY: &str =
    r#"{"layout_session":"temporary","reason":"writer_busy","message":"本次预览的布局不会保存"}"#;

pub(super) fn check(id: &str) -> Test<()> {
    require!(id == OLD, "upgrade requires rc-20261213-a1");
    let old = Batch::stage(OLD, "upgrade")?;
    let mut log = File::create_new(old.folder.join("evidence.jsonl"))?;
    let result = run(&old, &mut log);
    match &result {
        Ok(()) => writeln!(log, r#"{{"status":"pass","sessions":5}}"#)?,
        Err(e) => writeln!(log, r#"{{"status":"fail","reason":{:?}}}"#, e.to_string())?,
    }
    result
}

fn run(old: &Batch, log: &mut File) -> Test<()> {
    let (mut locks, image) = Batch::image(NEW)?;
    let new = Batch {
        folder: old.folder.clone(),
        root: old.root.clone(),
        exe: Batch::package(&old.folder.join("升级 目录"), &image, &mut locks)?,
        _locks: locks,
    };
    let old_bytes = old.exe.metadata()?.len();
    let new_bytes = image.len();
    writeln!(
        log,
        r#"{{"old":"{OLD}","old_image":"搬迁 目录/icon-layer.exe","old_bytes":{old_bytes},"new":"{NEW}","new_image":"升级 目录/icon-layer.exe","new_bytes":{new_bytes},"os":"windows","scope":"private_non_input","capture":"none","external_input":false,"test_root":"测试 根","cwd_tmp_temp":"测试 根/cwd","layout":"测试 根/target/IconLayer/layouts/preview","schema":2}}"#
    )?;
    require!(fs::read(&old.exe)? != image, "identical candidate builds");
    process::private(|desktop| sessions(old, &new, desktop, log))
}

fn writer_lock(path: &Path) -> Test<File> {
    // The product must be able to open the file normally and fail *locking*
    // it. Denying write sharing instead would exercise storage_unavailable.
    let file = File::options()
        .read(true)
        .write(true)
        .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)?;
    let meta = file.metadata()?;
    require!(
        meta.is_file() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0,
        "not the generated layout lock"
    );
    file.try_lock()?;
    Ok(file)
}

fn edit(
    child: &process::Child,
    hwnd: HWND,
    index: usize,
    delta: i16,
    log: &mut File,
) -> Test<view::View> {
    for i in 0..=index {
        let key = if i == 0 { VK_HOME } else { VK_DOWN };
        child.send(hwnd, WM_KEYDOWN, key.0 as usize)?;
        child.send(hwnd, WM_KEYUP, key.0 as usize)?;
    }
    let picked = view::read(child, hwnd, MODE, Some(index), log)?;
    child.send(hwnd, WM_MOUSEWHEEL, ((delta as u16 as usize) << 16) | 8)?;
    let zoomed = view::read(child, hwnd, MODE, Some(index), log)?;
    require!(
        (zoomed.boxes[index][3] - picked.boxes[index][3]).signum() == i32::from(delta.signum()),
        "zoom direction mismatch"
    );
    Ok(zoomed)
}

// Check the public v2 header/slot sequence. The consuming executable must
// additionally load the full record: UIA geometry + focus and no rewrite.
fn generations(slots: &Pair) -> Test<[u64; 2]> {
    let mut gens = [0; 2];
    for (i, bytes) in slots.iter().enumerate() {
        require!(
            bytes.len() >= 28 && bytes.starts_with(b"ILYT\x02"),
            "not a v2 layout"
        );
        let (payload, crc) = bytes.split_last_chunk::<4>().unwrap();
        let generation = u64::from_le_bytes(bytes[5..13].try_into()?);
        require!(
            generation > 0
                && usize::from(generation.is_multiple_of(2)) == i
                && crc32fast::hash(payload) == u32::from_le_bytes(*crc),
            "invalid slot parity or record checksum"
        );
        gens[i] = generation;
    }
    require!(gens[0].abs_diff(gens[1]) == 1, "nonconsecutive slots");
    Ok(gens)
}

fn sessions(old: &Batch, new: &Batch, desktop: &str, log: &mut File) -> Test<()> {
    let dir = old.root.join("target/IconLayer/layouts/preview");
    let mut defaults = None;
    let mut persisted = None;
    let mut previous = None;
    let mut last = 0;
    for (case, batch, index, delta, busy) in [
        ("a1-seed", old, 0, 120, false),
        ("a2-locked", new, 0, -120, true),
        ("a1-rollback", old, 0, 0, false),
        ("a2-save", new, 2, -240, false),
        ("a1-readback", old, 0, 0, false),
    ] {
        let save = !busy && delta != 0;
        let expected = if busy {
            "temporary/writer_busy"
        } else if save {
            "save"
        } else {
            "read_only_reopen"
        };
        writeln!(
            log,
            r#"{{"case":"{case}","expected":"{expected}","expected_exit":0,"wheel":{delta},"stdout":"{case}.stdout","stderr":"{case}.stderr"}}"#
        )?;
        let lease = busy
            .then(|| writer_lock(&dir.join("layout.lock")))
            .transpose()?;
        let (child, hwnd, fixture) = open_preview(batch, desktop, case, MODE, log)?;
        let observed = (|| -> Test<()> {
            let first = view::read(&child, hwnd, MODE, None, log)?;
            if let Some(prior) = if busy { &defaults } else { &persisted } {
                require!(&first == prior, "initial focus or item geometry differs");
            } else {
                require!(
                    last == 0 && !busy && first.focus.is_empty(),
                    "missing baseline"
                );
                defaults = Some(first);
                // Wait for the real idle commit so the first edit leaves two
                // distinct generations even on a very fast host.
                let deadline = Instant::now() + Duration::from_secs(5);
                while !dir.join("layout-a.bin").try_exists()? {
                    require!(Instant::now() < deadline, "no initial layout commit");
                    thread::sleep(Duration::from_millis(25));
                }
            }
            if delta != 0 {
                let edited = edit(&child, hwnd, index, delta, log)?;
                if save {
                    persisted = Some(edited);
                }
            }
            Ok(())
        })();
        child.close(hwnd, log)?;
        observed?;
        let stderr = fs::read_to_string(batch.folder.join(format!("{case}.stderr")))?;
        require!(
            fs::read(batch.folder.join(format!("{case}.stdout")))?.is_empty()
                && if busy {
                    stderr.lines().eq([BUSY])
                } else {
                    stderr.is_empty()
                },
            "unexpected output or layout session"
        );
        let mut outputs = [None, None];
        verify_outputs(
            batch,
            &set(&[".icon-layer-test", "IconLayer"]),
            &mut outputs,
            0,
        )?;
        let pair = outputs[0].take().ok_or("missing layout pair")?;
        for (name, bytes) in ["a", "b"].into_iter().zip(&pair) {
            File::create_new(batch.folder.join(format!("{case}-{name}.bin")))?.write_all(bytes)?;
        }
        let gens = generations(&pair)?;
        let latest = gens[0].max(gens[1]);
        let same = previous.as_ref() == Some(&pair);
        writeln!(
            log,
            r#"{{"case":"{case}","fixture":"测试 根/target/{fixture}","locked":{busy},"generations":{gens:?},"slots":["{case}-a.bin","{case}-b.bin"],"unchanged":{same},"cwd_empty":true,"package_unchanged":true}}"#
        )?;
        require!(
            if save { latest > last && !same } else { same },
            "missing commit or unexpected slot changes"
        );
        previous = Some(pair);
        last = latest;
        drop(lease);
        writeln!(log, r#"{{"case":"{case}","status":"pass"}}"#)?;
    }
    Ok(())
}

#[test]
fn upgrade_scope_rejects_other_inputs() {
    for id in ["p2", NEW, "rc-20261213-receipt-test", "rc-20261213-a1/.."] {
        assert!(check(id).is_err());
    }
}
