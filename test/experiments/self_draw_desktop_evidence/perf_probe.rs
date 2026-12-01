//! Identical release probe injected into both archived revisions; uses only
//! synthetic fixtures and directed messages on an inactive Desktop.
use super::*;
use std::{
    alloc::{GlobalAlloc, Layout as Allocation, System},
    time::Instant,
};

#[global_allocator]
static ALLOCATOR: Counted = Counted;

struct Counted;
thread_local! {
    static ALLOCS: Cell<Option<(u64, u64)>> = const { Cell::new(None) };
}
fn record(bytes: usize) {
    let _ = ALLOCS.try_with(|meter| {
        if let Some((calls, total)) = meter.get() {
            meter.set(Some((calls + 1, total + bytes as u64)));
        }
    });
}
// The meter is thread-local and disabled during timed batches. Windows,
// DirectWrite and Direct2D allocations are intentionally outside its scope.
unsafe impl GlobalAlloc for Counted {
    unsafe fn alloc(&self, layout: Allocation) -> *mut u8 {
        record(layout.size());
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Allocation) -> *mut u8 {
        record(layout.size());
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn realloc(&self, at: *mut u8, layout: Allocation, bytes: usize) -> *mut u8 {
        record(bytes);
        unsafe { System.realloc(at, layout, bytes) }
    }
    unsafe fn dealloc(&self, at: *mut u8, layout: Allocation) {
        unsafe { System.dealloc(at, layout) };
    }
}

const VIEW: RECT = RECT {
    left: 20,
    top: 20,
    right: 2550,
    bottom: 1380,
};
const CLASS: windows::core::PCWSTR = w!("DesktopOrganizer.SelfDrawDesktop.PerfProbe.v1");
const ORIGIN: Point = p(115, 152);
const GRAB: Point = p(ORIGIN.x + 28, ORIGIN.y + 40);

const fn seed(pt: Point) -> (Point, bool) {
    (p(pt.x + VIEW.left + 20, pt.y + VIEW.top), false)
}
const fn seed_list<const N: usize>() -> [(Point, bool); N] {
    let mut seeds = [seed(ORIGIN); N];
    let mut count = 1;
    let mut slot = 0;
    while count < N {
        let (col, row) = (slot / 9, slot % 9);
        if row != 1 || col > 3 {
            seeds[count] = seed(p(col * 115, row * 150 + 2));
            count += 1;
        }
        slot += 1;
    }
    seeds
}
static SEEDS_84: [(Point, bool); 84] = seed_list();
static SEEDS_168: [(Point, bool); 168] = seed_list();

struct Bench {
    hwnd: HWND,
    state: Box<Window>,
}
impl Bench {
    fn new(instance: HINSTANCE, count: usize) -> Result<Self> {
        let host = Rc::new(ReplayHost {
            seeds: match count {
                84 => &SEEDS_84,
                168 => &SEEDS_168,
                _ => unreachable!(),
            },
        });
        let mut model = Model::new(
            &*host,
            Area {
                work: VIEW,
                monitor: VIEW,
            },
            144,
        )?;
        // Populate the same DWrite and D2D resources in both revisions. Some
        // labels need expansion and each synthetic premultiplied icon is unique.
        for entry in &mut model.entries {
            entry.name = if entry.id % 3 == 0 {
                format!("{:03} 桌面性能工作区 示例文档与图标折行", entry.id)
            } else {
                format!("{:03} 项目", entry.id)
            };
            for (index, px) in entry.icon.bytes.chunks_exact_mut(4).enumerate() {
                let (x, y) = (index % 74, index / 74);
                if !(5..70).contains(&x) || !(6..68).contains(&y) {
                    px.fill(0);
                } else {
                    px[0] = (entry.id * 9 + y) as u8;
                    px[1] = (entry.id * 7 + x) as u8;
                    px[2] = (entry.id * 11 + x + y) as u8;
                }
            }
        }
        model.layout()?;
        let state = Box::new(Window {
            host,
            model: RefCell::new(model),
            busy: Cell::new(false),
            inspect: None,
            folder_icons: RefCell::new(None),
        });
        let hwnd = unsafe {
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                CLASS,
                w!("Isolated desktop performance probe"),
                WS_POPUP | WS_VISIBLE,
                VIEW.left,
                VIEW.top,
                VIEW.right - VIEW.left,
                VIEW.bottom - VIEW.top,
                None,
                None,
                Some(instance),
                None,
            )?;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, &*state as *const Window as isize);
            let _ = SendMessageW(hwnd, WM_SETFOCUS, None, None);
            hwnd
        };
        Ok(Self { hwnd, state })
    }
    fn message(&self, kind: u32, flags: usize, at: Point) {
        let lp = (at.x as u16 as usize) | ((at.y as u16 as usize) << 16);
        unsafe {
            SendMessageW(
                self.hwnd,
                kind,
                Some(WPARAM(flags)),
                Some(LPARAM(lp as isize)),
            );
        }
    }
    fn paint(&self) -> Result<()> {
        self.state.model.borrow_mut().paint(self.hwnd)
    }
    fn snapshot(&self, out: &Path, tag: &str, pixels: bool) -> Result<Value> {
        self.paint()?;
        let state = self.state.model.borrow();
        if pixels {
            fs::write(
                out.join(format!("{tag}.bgra")),
                state.render.perf_probe_pixels(),
            )?;
        }
        let v = state.inspect();
        Ok(json!({
            "hover":v["hover"],"focus":v["focus"],"selected":v["selected"],
            "anchor":v["anchor"],"capture":v["captured"],"drag":v["drag"],
            "items":v["items"],"last_action":v["last_action"],
        }))
    }
    fn hover(&self, at: Point) {
        self.message(WM_MOUSEMOVE, 0, at);
    }
    fn down(&self, at: Point) {
        self.message(WM_LBUTTONDOWN, BUTTON, at);
    }
    fn move_held(&self, at: Point) {
        self.message(WM_MOUSEMOVE, BUTTON, at);
    }
    fn up(&self, at: Point) {
        self.message(WM_LBUTTONUP, 0, at);
    }
}
impl Drop for Bench {
    fn drop(&mut self) {
        unsafe {
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

fn measure<T>(iterations: usize, mut operation: impl FnMut(usize) -> T) -> Value {
    let mut batch = || {
        for i in 0..iterations {
            std::hint::black_box(operation(i));
        }
    };
    batch();
    let times: Vec<_> = (0..7)
        .map(|_| {
            let start = Instant::now();
            batch();
            start.elapsed().as_secs_f64() * 1e9 / iterations as f64
        })
        .collect();
    ALLOCS.set(Some((0, 0)));
    batch();
    let (calls, bytes) = ALLOCS.take().unwrap();
    json!({"iterations_per_round":iterations,"ns_per_op_rounds":times,
        "rust_alloc_calls_batch":calls,"rust_requested_bytes_batch":bytes})
}

fn profile(instance: HINSTANCE, count: usize, out: &Path) -> Result<Value> {
    let window = Bench::new(instance, count)?;
    let dpi = unsafe { GetDpiForWindow(window.hwnd.0) };
    assert_eq!(
        dpi, 144,
        "the replay fixture and actual HWND use matched 150% DPI"
    );
    let show_pixels = count == 84;
    let tag = format!("n{count}");
    window.hover(GRAB);
    let hover = window.snapshot(out, &format!("{tag}-hover"), show_pixels)?;
    assert_eq!(hover["hover"], 0);
    let hover_positions = {
        let state = window.state.model.borrow();
        let mut positions: Vec<_> = state
            .visuals
            .iter()
            .map(|v| p(v.icon.left + 12, v.icon.top + 40))
            .collect();
        // Controlled misses in the empty corridor around the active item.
        positions.extend([p(1, 1), p(320, 175), p(430, 170)]);
        positions
    };
    let hover_messages = measure(4096, |i| {
        let index = (i * 7 + i / 11) % hover_positions.len();
        window.hover(hover_positions[index]);
    });
    window.hover(GRAB);
    let paint_hover = measure(17, |_| window.paint().unwrap());

    window.down(GRAB);
    window.move_held(p(GRAB.x + 20, GRAB.y));
    let same = window.snapshot(out, &format!("{tag}-same"), false)?;
    assert_eq!(same["drag"]["placements"], json!([]));
    let drag_same_messages = measure(2048, |i| {
        window.move_held(p(GRAB.x + 5 + (i % 49) as i32, GRAB.y))
    });
    window.move_held(p(GRAB.x + 65, GRAB.y));
    let across = window.snapshot(out, &format!("{tag}-drag"), show_pixels)?;
    assert_eq!(across["drag"]["delta"], json!([65, 0]));
    assert_eq!(across["drag"]["placements"][0]["cell"], json!([230, 152]));
    let drag_across_messages = measure(2048, |i| {
        window.move_held(p(GRAB.x + [56, 59, 65, 68, 66, 57, 55, 71][i % 8], GRAB.y));
    });
    window.move_held(p(GRAB.x + 65, GRAB.y));
    let paint_drag = measure(17, |_| window.paint().unwrap());
    window.up(p(GRAB.x + 65, GRAB.y));
    let release = window.snapshot(out, &format!("{tag}-release"), false)?;
    assert_eq!(release["last_action"]["kind"], "reorder");
    let moved_item = |state: &Value| {
        state["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["id"] == 0)
            .unwrap()["cell"]
            .clone()
    };
    assert_eq!(moved_item(&release), json!([230, 152]));

    // Begin on the right and reorder back and forth. Each operation is a
    // down/move/up triplet; text/layout work on commit is part of the measure.
    let reorder_gesture = measure(64, |i| {
        let (source, delta) = if i % 2 == 0 {
            (p(GRAB.x + 115, GRAB.y), -65)
        } else {
            (GRAB, 65)
        };
        let end = p(source.x + delta, source.y);
        window.down(source);
        window.move_held(end);
        window.up(end);
    });
    let final_state = window.snapshot(out, &format!("{tag}-end"), false)?;
    assert_eq!(moved_item(&final_state), json!([230, 152]));
    Ok(json!({
        "items":count,"actual_window_dpi":dpi,
        "metrics":{"hover_message":hover_messages,"drag_same_cell_message":drag_same_messages,
            "drag_across_cell_message":drag_across_messages,"settled_reorder_gesture":reorder_gesture,
            "paint_hover_d2d_layered":paint_hover,"paint_drag_d2d_layered":paint_drag},
        "states":{"hover":hover,"same":same,"across":across,"release":release,"final":final_state},
    }))
}

fn paint_control(instance: HINSTANCE, out: &Path) -> Result<Value> {
    let window = Bench::new(instance, 168)?;
    let dpi = unsafe { GetDpiForWindow(window.hwnd.0) };
    assert_eq!(dpi, 144);
    window.hover(GRAB);
    let hover = window.snapshot(out, "n168-hover", true)?;
    let paint_hover = measure(27, |_| window.paint().unwrap());
    window.down(GRAB);
    let end = p(GRAB.x + 65, GRAB.y);
    window.move_held(end);
    let drag = window.snapshot(out, "n168-drag", true)?;
    assert_eq!(drag["drag"]["placements"][0]["cell"], json!([230, 152]));
    let paint_drag = measure(27, |_| window.paint().unwrap());
    window.up(end);
    Ok(json!({
        "items":168,"actual_window_dpi":dpi,
        "metrics":{"paint_hover_d2d_layered":paint_hover,"paint_drag_d2d_layered":paint_drag},
        "states":{"hover":hover,"drag":drag},
    }))
}

fn performance() -> Result<()> {
    let out = PathBuf::from(std::env::var_os("SELF_DRAW_PERF_OUTPUT").ok_or("set private output")?);
    let input = Desktop(unsafe { OpenInputDesktop(0, 0, 1) });
    let old = unsafe { GetThreadDesktop(GetCurrentThreadId()) };
    let name: Vec<_> = format!("DesktopOrganizer.PerfProbe.{}", std::process::id())
        .encode_utf16()
        .chain([0])
        .collect();
    let null = std::ptr::null_mut();
    let isolated =
        Desktop(unsafe { CreateDesktopW(name.as_ptr(), std::ptr::null(), null, 0, 0x00cf, null) });
    let input_name = desktop_name(input.0)?;
    assert_ne!(input_name, desktop_name(isolated.0)?);
    assert_ne!(unsafe { SetThreadDesktop(isolated.0) }, 0);
    let _restore = PreviousDesktop(old);
    let instance = HINSTANCE(unsafe {
        windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null())
    });
    unsafe {
        assert!(
            !SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).is_null()
        );
        assert_ne!(
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(procedure),
                hInstance: instance,
                lpszClassName: CLASS,
                ..Default::default()
            }),
            0
        );
    }
    let runs = if std::env::var_os("SELF_DRAW_PERF_PAINT_CONTROL").is_some() {
        vec![paint_control(instance, &out)?]
    } else {
        vec![profile(instance, 84, &out)?, profile(instance, 168, &out)?]
    };
    let current = Desktop(unsafe { OpenInputDesktop(0, 0, 1) });
    assert_eq!(desktop_name(current.0)?, input_name);
    fs::write(
        out.join("result.json"),
        serde_json::to_vec_pretty(&json!({
            "production_wndproc":true,"input_desktop_unchanged":true,
            "window_client_size":[VIEW.right-VIEW.left,VIEW.bottom-VIEW.top],
            "rounds":7,"profiles":runs
        }))?,
    )?;
    Ok(())
}

#[test]
#[ignore = "run via Measure-DesktopHotPath.ps1 against isolated archived revisions"]
fn desktop_hot_path_probe() {
    std::thread::spawn(|| performance().map_err(|error| error.to_string()))
        .join()
        .unwrap()
        .unwrap();
}
