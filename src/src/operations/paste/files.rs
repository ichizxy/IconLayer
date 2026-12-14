//! Fail-if-exists copy with progress. For a cross-volume cut, the copy
//! receipt is necessary but not sufficient permission to retire a source.
use super::*;
use std::{
    ffi::c_void,
    fs::File,
    io::Read,
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
        mpsc,
    },
    time::Duration,
};
use windows::{
    Win32::{Foundation::*, Storage::FileSystem::*},
    core::{HRESULT, HSTRING},
};

fn identity(file: HANDLE) -> Option<FILE_ID_INFO> {
    let mut info = FILE_ID_INFO::default();
    unsafe {
        GetFileInformationByHandleEx(
            file,
            FileIdInfo,
            (&raw mut info).cast(),
            size_of_val(&info) as u32,
        )
        .ok()?;
    }
    (info.FileId.Identifier != [0; 16]).then_some(info)
}

#[derive(Default)]
struct CopyState {
    stop: AtomicBool,
    bytes: AtomicU64,
    total: AtomicU64,
    created: Mutex<Option<FILE_ID_INFO>>,
}

unsafe extern "system" fn update(
    total: i64,
    done: i64,
    _: i64,
    _: i64,
    _: u32,
    _: LPPROGRESS_ROUTINE_CALLBACK_REASON,
    _: HANDLE,
    destination: HANDLE,
    context: *const c_void,
) -> COPYPROGRESSROUTINE_PROGRESS {
    // Only atomics and the receipt cross the worker/STA boundary. The
    // synchronous CopyFileEx call cannot outlive its scoped context.
    let state = unsafe { &*context.cast::<CopyState>() };
    if let Ok(mut created) = state.created.lock()
        && created.is_none()
    {
        *created = identity(destination);
    }
    state.total.store(total.max(0) as u64, Relaxed);
    state.bytes.store(done.max(0) as u64, Relaxed);
    if state.stop.load(Relaxed) {
        PROGRESS_CANCEL
    } else {
        PROGRESS_CONTINUE
    }
}

fn copy_file(
    src: &Bound,
    path: &Path,
    progress: &Progress,
    state: &CopyState,
) -> AppResult<windows::core::Result<()>> {
    let from = HSTRING::from(&src.source);
    let to = HSTRING::from(path.as_os_str());
    std::thread::scope(|scope| {
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .spawn_scoped(scope, move || {
                let result = unsafe {
                    CopyFileExW(
                        &from,
                        &to,
                        Some(update),
                        Some(std::ptr::from_ref(state).cast()),
                        None,
                        COPY_FILE_FAIL_IF_EXISTS,
                    )
                };
                let _ = tx.send(result);
            })
            .map_err(|e| e.to_string())?;
        loop {
            match rx.recv_timeout(Duration::from_millis(70)) {
                Ok(result) => return Ok(result),
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if progress
                        .tick(
                            "正在复制",
                            path,
                            state.bytes.load(Relaxed),
                            state.total.load(Relaxed),
                        )
                        .is_err()
                    {
                        state.stop.store(true, Relaxed);
                    }
                }
                Err(_) => return Ok(Err(E_FAIL.into())),
            }
        }
    })
}

// An unenumerable stream set is not an empty one. Do not infer that a
// destination filesystem preserved streams it cannot even represent.
fn single_stream(src: &Bound) -> bool {
    let mut info = WIN32_FIND_STREAM_DATA::default();
    unsafe {
        let Ok(stream) = FindFirstStreamW(
            &HSTRING::from(&src.source),
            FindStreamInfoStandard,
            (&raw mut info).cast(),
            None,
        ) else {
            return false;
        };
        let plain = info
            .cStreamName
            .iter()
            .copied()
            .take_while(|&c| c != 0)
            .eq("::$DATA".encode_utf16());
        let end = FindNextStreamW(stream, (&raw mut info).cast())
            .is_err_and(|e| e.code() == HRESULT::from_win32(ERROR_HANDLE_EOF.0));
        let _ = FindClose(stream);
        plain && end
    }
}

#[test]
fn copy_callback_cancels_without_consuming_source() -> AppResult<()> {
    use std::io::Write;
    crate::fixture::project_target()?;
    let root = crate::fixture::fresh_dir("paste-progress")?;
    let input = root.join("input");
    let output = root.join("output");
    File::create_new(&input)
        .and_then(|mut file| file.write_all(&vec![5; 2 * 1024 * 1024]))
        .map_err(|e| e.to_string())?;
    let src = Bound::capture(&input)?;
    let state = CopyState::default();
    state.stop.store(true, Relaxed);
    let result = copy_file(&src, &output, &Progress::new(None, &|| Ok(())), &state)?;
    assert!(result.is_err() && vacant(&output) && src.valid());
    assert!(state.total.load(Relaxed) > 0);
    Ok(())
}

pub(super) fn movable(src: &Bound) -> bool {
    Path::new(&src.source).symlink_metadata().is_ok_and(|m| {
        m.is_file()
            && m.file_attributes()
                & (FILE_ATTRIBUTE_READONLY
                    | FILE_ATTRIBUTE_ENCRYPTED
                    | FILE_ATTRIBUTE_REPARSE_POINT)
                    .0
                == 0
    }) && single_stream(src)
}

fn verify(
    source: &File,
    target: &File,
    path: &Path,
    length: u64,
    progress: &Progress,
) -> AppResult<()> {
    let mut left = vec![0; 1024 * 1024];
    let mut right = vec![0; left.len()];
    let mut checked = 0;
    let (mut a, mut b) = (source, target);
    while checked < length {
        progress.tick("正在核对", path, checked, length)?;
        let n = (length - checked).min(left.len() as u64) as usize;
        a.read_exact(&mut left[..n]).map_err(|e| e.to_string())?;
        b.read_exact(&mut right[..n]).map_err(|e| e.to_string())?;
        if left[..n] != right[..n] {
            return Err("副本内容与原件不同".into());
        }
        checked += n as u64;
    }
    Ok(())
}

fn retire_source(
    src: &Bound,
    dst: &Bound,
    created: FILE_ID_INFO,
    length: u64,
    progress: &Progress,
    retire: Retire,
) -> AppResult<()> {
    // Reopen both endpoints without write/delete sharing. The source
    // handle used for comparison is the *same handle* used for retirement.
    let open = |item: &Bound, rights: u32| {
        File::options()
            .access_mode(GENERIC_READ.0 | rights)
            .share_mode(FILE_SHARE_READ.0)
            .custom_flags((FILE_FLAG_OPEN_NO_RECALL | FILE_FLAG_OPEN_REPARSE_POINT).0)
            .open(&item.source)
            .map_err(|e| e.to_string())
    };
    let source = open(src, DELETE.0)?;
    let target = open(dst, GENERIC_WRITE.0)?;
    src.validate()?;
    dst.validate()?;
    if identity(HANDLE(target.as_raw_handle())) != Some(created)
        || source.metadata().map_err(|e| e.to_string())?.len() != length
        || target.metadata().map_err(|e| e.to_string())?.len() != length
    {
        return Err("源或副本已变化".into());
    }
    target.sync_all().map_err(|e| e.to_string())?;
    verify(&source, &target, Path::new(&dst.source), length, progress)?;
    progress.check()?;
    src.validate()?;
    dst.validate()?;
    if !movable(src) || !single_stream(dst) {
        return Err("无法核对所有数据流".into());
    }
    retire(&source)
}

pub(super) fn copy(
    src: &Bound,
    dir: &Bound,
    path: &Path,
    moving: bool,
    progress: &Progress,
    retire: Retire,
) -> AppResult<Commit> {
    let source = transfer::pin(src, false)?;
    let length = source.metadata().map_err(|e| e.to_string())?.len();
    let state = CopyState::default();
    progress.check()?;
    src.validate()?;
    dir.validate()?;
    let result = copy_file(src, path, progress, &state)?;
    if let Err(e) = result {
        if state.stop.load(Relaxed) {
            return Ok(if vacant(path) {
                Commit::Cancelled
            } else {
                Commit::Aborted
            });
        }
        if [ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS]
            .iter()
            .any(|code| e.code() == HRESULT::from_win32(code.0))
        {
            return Err("目标已存在".into());
        }
        if vacant(path) {
            return Err(crate::shell::error(e));
        }
        return Ok(Commit::Uncertain(crate::shell::error(e)));
    }
    let captured = state.created.into_inner().ok().flatten();
    let receipt = dir.child(path).and_then(|dst| {
        let file = transfer::pin(&dst, false)?;
        if captured.is_none()
            || identity(HANDLE(file.as_raw_handle())) != captured
            || !file.metadata().is_ok_and(|m| m.len() == length)
            || same(src, &dst)
            || !src.valid()
        {
            return Err("无法核对副本身份或长度".into());
        }
        Ok(dst)
    });
    let (Ok(dst), Some(id)) = (receipt, captured) else {
        return Ok(Commit::Uncertain("无法核对副本，原件未移动".into()));
    };
    if !moving {
        return Ok(Commit::Done(dst));
    }
    drop(source);
    if let Err(error) = retire_source(src, &dst, id, length, progress, retire) {
        return Ok(if src.valid() && dst.valid() {
            Commit::CopiedOnly(dst, error)
        } else {
            Commit::Uncertain(error)
        });
    }
    Ok(if vacant(Path::new(&src.source)) && dst.valid() {
        Commit::Done(dst)
    } else {
        Commit::Uncertain("无法核对移动结果".into())
    })
}
