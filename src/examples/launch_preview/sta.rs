//! Bounded command set for the direct STA checks. Never relay user options,
//! infer success from child exit alone, or open an existing fixture.
use super::*;
use std::os::windows::io::AsRawHandle;
use windows::Win32::Foundation::HANDLE;

#[derive(Copy, Clone, Eq, PartialEq)]
pub(super) enum Entry {
    Preview,
    ShellPreview,
    Shell,
    Drop,
    Menu,
    Cross,
}

impl Entry {
    pub fn flag(self) -> &'static str {
        match self {
            Self::Preview => "",
            Self::ShellPreview => "--preview-shell",
            Self::Shell => "--check-shell",
            Self::Drop => "--check-drag-drop",
            Self::Menu => "--check-context-menu",
            Self::Cross => "--check-cross-screen",
        }
    }

    pub fn parse(id: &str, flag: Option<&str>) -> Test<Option<Self>> {
        const RECEIPT: &str = "rc-20261213-receipt-test";
        let Some(flag) = flag else {
            require!(
                !id.eq_ignore_ascii_case(RECEIPT),
                "receipt test requires --check-shell"
            );
            return Ok(None);
        };
        require!(
            matches!(id, "rc-20261213-a1" | "rc-20261213-a2")
                || id == RECEIPT && flag == Self::Shell.flag(),
            "direct checks require the approved release"
        );
        [Self::Shell, Self::Drop, Self::Menu, Self::Cross]
            .into_iter()
            .find(|e| e.flag() == flag)
            .map(Some)
            .ok_or_else(|| "unsupported direct check".into())
    }

    pub fn run(self, batch: &Batch, desk: &str, log: &mut File) -> Test<()> {
        let flag = self.flag();
        let label = &flag[2..];
        let expected = match self {
            Self::Drop => 2,
            Self::Cross => 4,
            _ => 3,
        };
        writeln!(
            log,
            r#"{{"check":"{flag}","expected_exit":0,"expected_receipts":{expected},"stdout":"{label}.stdout","stderr":"{label}.stderr"}}"#
        )?;
        let child = process::Child::start(batch, desk, label, self)?;
        let pid = child.pid;
        let code = child.wait_check(self == Self::Drop, log)?;
        let raw = fs::read_to_string(batch.folder.join(format!("{label}.stdout")))?;
        let publications = raw
            .matches("PASS witness publication: one report, no PID.tmp at +200ms")
            .count();
        let target = batch.root.join("target");
        let prefix = format!(
            "{}-{pid}-",
            if self == Self::Drop { "ole" } else { "shell" }
        );
        let fixtures: Vec<_> = names(&target)?
            .into_iter()
            .filter(|s| s.starts_with(&prefix))
            .collect();
        require!(fixtures.len() == 1, "missing unique fixture");
        let name = &fixtures[0];
        let dir = target.join(name);
        writeln!(
            log,
            r#"{{"fixture":"测试 根/target/{name}","publications":{publications},"invocations":{}}}"#,
            raw.matches("InvokeCommand:").count()
        )?;
        if self == Self::Shell && code != 0 && dir.join("新建 目录/original.exe").is_file() {
            let seal = fs::read_to_string(target.join(format!(".receipt-{name}")))?;
            let original = dir.join("新建 目录/original.exe");
            let current = dir.join(SHELL[0]);
            let same = fs::read(&original)? == fs::read(&current)?;
            let old = seal_matches(&original, &seal)?;
            let new = seal_matches(&current, &seal)?;
            writeln!(
                log,
                r#"{{"replaced_witness":true,"same_bytes":{same},"original_matches_seal":{old},"current_matches_seal":{new},"receipt_exists":{}}}"#,
                dir.join("received.utf16").try_exists()?
            )?;
        }
        if raw.contains(r#""status":"blocked""#) {
            writeln!(log, r#"{{"check":"{flag}","status":"blocked"}}"#)?;
            return Err("required environment unavailable".into());
        }
        require!(
            code == 0
                && raw.lines().last()
                    == Some(format!(r#"{{"check":"{flag}","status":"pass"}}"#).as_str()),
            "direct check failed; see stdout and stderr"
        );
        require!(
            publications == expected && !names(&dir)?.iter().any(|n| n.ends_with(".tmp")),
            "incorrect witness count"
        );
        require!(
            names(&batch.root.join("cwd"))?.is_empty()
                && names(batch.exe.parent().unwrap())? == set(&["icon-layer.exe"])
                && names(&batch.root)? == set(&["cwd", "target"])
                && !target.join("IconLayer").try_exists()?,
            "unexpected working or layout output"
        );
        let folder = dir.join("新建 目录");
        let preset = ["--启动", "带 空格"];
        match self {
            Self::Shell => {
                report(
                    &folder,
                    "double-click",
                    Some(&batch.root.join("cwd")),
                    &[],
                    &[],
                )?;
                for file in ["enter-link", "single-link"] {
                    report(&folder, file, Some(&folder), &preset, &[])?
                }
                require!(
                    names(&folder)?
                        == set(&[
                            "replacement.bin",
                            "double-click.utf16",
                            "enter-link.utf16",
                            "single-link.utf16",
                        ])
                        && !dir.join("received.utf16").try_exists()?,
                    "unexpected shell receipt or missing rejected copy"
                );
                let seal = fs::read_to_string(target.join(format!(".receipt-{name}")))?;
                let restored = dir.join(SHELL[0]);
                let rejected = folder.join("replacement.bin");
                let image = fs::read(&batch.exe)?;
                let same = fs::read(&restored)? == image && fs::read(&rejected)? == image;
                let old = seal_matches(&restored, &seal)?;
                let new = seal_matches(&rejected, &seal)?;
                writeln!(
                    log,
                    r#"{{"same_bytes":{same},"restored_matches_seal":{old},"rejected_matches_seal":{new}}}"#
                )?;
                require!(same && old && !new, "incorrect restored witness identity");
                require!(
                    fs::read(dir.join("改名后.txt"))? == b"own transfer"
                        && fs::read(dir.join("新增.txt"))? == b"new"
                        && !dir.join(SHELL[3]).try_exists()?,
                    "shell refresh mismatch"
                );
            }
            Self::Menu => {
                for file in ["f10-release", "right-release", "context-open"] {
                    report(&folder, file, Some(&folder), &preset, &[])?
                }
                for popup in [
                    "background",
                    "file",
                    "multi",
                    "extended-folder",
                    "computer",
                    "bin",
                    "keyboard",
                    "shift-f10",
                    "shift-right",
                    "shortcut-command",
                    "stale",
                    "lost-host",
                ] {
                    require!(
                        raw.matches(&format!("PASS native popup {popup}:")).count() == 1,
                        "missing menu scenario"
                    );
                }
                require!(
                    raw.matches("InvokeCommand:").count() == 3
                        && raw.contains("PASS stale shortcut during popup: refused, no receipt")
                        && !dir.join("received.utf16").try_exists()?
                        && dir.join("菜单关闭后.lnk").is_file(),
                    "menu invocation mismatch"
                );
            }
            Self::Cross => {
                let paths = [dir.join(SHELL[2]), dir.join(SHELL[3])];
                for side in ["same", "cross"] {
                    report(&folder, &format!("{side}-0"), None, &[], &paths)?;
                    report(
                        &folder,
                        &format!("{side}-1"),
                        Some(&folder),
                        &preset,
                        &paths,
                    )?;
                }
                for (file, bytes) in [
                    (SHELL[2], "own transfer"),
                    (SHELL[3], "second"),
                    ("外部来源.txt", "incoming"),
                ] {
                    require!(
                        fs::read(dir.join(file))? == bytes.as_bytes()
                            && fs::read(folder.join(file))? == bytes.as_bytes(),
                        "cross copy mismatch"
                    );
                }
                require!(
                    raw.matches("PASS registered target source=").count() == 6
                        && raw.matches(r#""preview_refused":true"#).count() == 5,
                    "missing registered or rejection route"
                );
            }
            Self::Drop => {
                let paths = [dir.join("一 份.txt"), dir.join("two & 2.txt")];
                report(&dir, "app", None, &[], &paths)?;
                report(
                    &dir,
                    "received",
                    Some(&dir.join("工作 目录")),
                    &["--固定", "保留 空格"],
                    &paths,
                )?;
                for (path, bytes) in paths.iter().zip(["first", "second"]) {
                    require!(!path.try_exists()?, "source not moved");
                    for sub in ["move", "copy", "linked folder"] {
                        require!(
                            fs::read(dir.join(sub).join(path.file_name().unwrap()))?
                                == bytes.as_bytes(),
                            "transfer bytes mismatch"
                        );
                    }
                }
                let tsv = fs::read_to_string(dir.join("checks.tsv"))?;
                let rows: Vec<_> = tsv
                    .lines()
                    .skip(1)
                    .filter_map(|s| s.strip_prefix("PASS\t")?.split_once('\t').map(|p| p.0))
                    .collect();
                require!(
                    rows == [
                        "application",
                        "application-link",
                        "outbound",
                        "reject",
                        "identity",
                        "changed-target",
                        "stale",
                        "binding",
                        "host-lease",
                        "cancel",
                        "layout",
                        "revoke",
                        "recycle-bin",
                        "right-drag",
                        "queued-release",
                        "queued-cancel",
                        "button-up-binding",
                        "DoDragDrop",
                        "incoming-copy",
                        "folder-link",
                        "alt",
                        "ctrl-shift",
                        "move",
                        "drag-drop"
                    ] && tsv.lines().count() == 25
                        && raw.contains("(no Drop)"),
                    "incomplete OLE checks"
                );
            }
            _ => unreachable!(),
        }
        writeln!(
            log,
            r#"{{"check":"{flag}","verified_receipts":{expected},"verified_files":true,"cwd_empty":true,"package_unchanged":true}}"#
        )?;
        Ok(())
    }
}

// Check the UTF-16 receipts themselves, not just the driver's PASS strings.
fn report(
    base: &Path,
    name: &str,
    cwd: Option<&Path>,
    preset: &[&str],
    paths: &[PathBuf],
) -> Test<()> {
    let data = fs::read(base.join(format!("{name}.utf16")))?;
    require!(
        data.len().is_multiple_of(2) && data.ends_with(&[0, 0]),
        "incomplete receipt"
    );
    let words: Vec<_> = data
        .chunks_exact(2)
        .map(|w| u16::from_le_bytes([w[0], w[1]]))
        .collect();
    let fields: Vec<_> = words[..words.len() - 1]
        .split(|u| *u == 0)
        .map(String::from_utf16)
        .collect::<Result<_, _>>()?;
    let expected = preset
        .iter()
        .copied()
        .chain(paths.iter().map(|p| p.to_str().unwrap()));
    require!(
        cwd.is_none_or(|p| p == Path::new(&fields[0]))
            && fields.iter().skip(1).map(String::as_str).eq(expected),
        "witness arguments or working directory differ"
    );
    Ok(())
}

// Distinguish a replaced file from a byte-identical, already registered one.
// Compare the NTFS identity, but do not put a volume serial in the report.
fn seal_matches(exe: &Path, seal: &str) -> Test<bool> {
    let file = pin(exe, false)?;
    let mut id = FILE_ID_INFO::default();
    unsafe {
        GetFileInformationByHandleEx(
            HANDLE(file.as_raw_handle()),
            FileIdInfo,
            (&raw mut id).cast(),
            size_of_val(&id) as u32,
        )?
    }
    let prefix = format!(
        "f{:016x}{:032x}.",
        id.VolumeSerialNumber,
        u128::from_le_bytes(id.FileId.Identifier)
    );
    Ok(seal.starts_with(&prefix))
}
