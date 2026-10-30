mod animation_clock;
pub mod atomic_file;
pub mod backup_files;
mod bitmap;
mod blank_input;
pub mod catalog;
mod desktop;
mod desktop_icons;
pub mod diagnostics;
mod dialog;
mod hotkey;
mod icon_guard;
mod image_decoder;
mod input_region;
mod instance;
mod native_desktop;
mod notification;
mod ole;
mod process_io;
mod recovery;
mod render;
mod running;
mod runtime;
mod shell;
mod shell_changes;
mod shortcut_target;
mod startup;
mod tooltip;
mod tray;

use crate::application::AppResult;
pub use process_io::report_error;

pub fn launch() -> AppResult<()> {
    let mut args: Vec<_> = std::env::args().skip(1).collect();
    // Private child mode: no windows, configuration, catalog or instance acquisition.
    if args == ["--internal-icon-guard"] {
        return icon_guard::run();
    }
    if args == ["--internal-icon-guard-restore", "visible"] {
        return icon_guard::run_restore(true);
    }
    if args == ["--internal-icon-guard-restore", "hidden"] {
        return icon_guard::run_restore(false);
    }
    if args == ["--internal-icon-guard-probe-parent"] {
        return icon_guard::probe_parent();
    }
    process_io::prepare();
    if args == ["--blank-input-check"] {
        println!("{}", serde_json::to_string_pretty(&blank_input::probe()?)?);
        return Ok(());
    }
    if args == ["--blank-desktop-check"] {
        let _instance = instance::Instance::acquire()?;
        println!(
            "{}",
            serde_json::to_string_pretty(&blank_input::probe_real()?)?
        );
        return Ok(());
    }
    if args == ["--icon-guard-check"] {
        println!("{}", serde_json::to_string_pretty(&icon_guard::probe()?)?);
        return Ok(());
    }
    let config_path = if let Some(position) = args.iter().position(|a| a == "--config") {
        if position + 2 != args.len() {
            return Err("--config 必须在最后并带有配置文件路径".into());
        }
        let path = std::path::absolute(&args[position + 1])?;
        args.truncate(position);
        Some(path)
    } else {
        None
    };
    let smoke = args.iter().any(|a| a == "--smoke-test");
    args.retain(|a| a != "--smoke-test");
    let region_input = !args.iter().any(|a| a == "--legacy-layered-input");
    args.retain(|a| a != "--region-input" && a != "--legacy-layered-input");
    if args.is_empty() {
        args.push("--workspace".into());
    }
    if args == ["--quit"] {
        return instance::quit();
    }
    if args == ["--diagnose"] {
        return desktop::diagnose();
    }
    if args == ["--running-status"] {
        println!("{}", serde_json::to_string_pretty(&running::snapshot())?);
        return Ok(());
    }
    if args == ["--dialog-check"] {
        return dialog::probe();
    }
    if args == ["--dialog-preview"] {
        return dialog::preview();
    }
    if args == ["--shell-items-check"] {
        println!(
            "{}",
            serde_json::to_string_pretty(&diagnostics::probe_desktop_items()?)?
        );
        return Ok(());
    }
    if args == ["--desktop-view-check"] {
        println!(
            "{}",
            serde_json::to_string_pretty(&shell::desktop_capabilities()?)?
        );
        return Ok(());
    }
    if args == ["--native-filter-check"] {
        let _instance = instance::Instance::acquire()?;
        println!(
            "{}",
            serde_json::to_string_pretty(&native_desktop::filtered_probe::run()?)?
        );
        return Ok(());
    }
    if args == ["--native-filter-preview"] {
        let _instance = instance::Instance::acquire()?;
        println!(
            "{}",
            serde_json::to_string_pretty(&native_desktop::filtered_probe::preview(smoke, false)?)?
        );
        return Ok(());
    }
    if args == ["--native-system-view-check"] {
        let _instance = instance::Instance::acquire()?;
        println!(
            "{}",
            serde_json::to_string_pretty(&native_desktop::filtered_probe::preview(true, true)?)?
        );
        return Ok(());
    }
    if args == ["--native-direct-view-check"] {
        let _instance = instance::Instance::acquire()?;
        println!(
            "{}",
            serde_json::to_string_pretty(&native_desktop::filtered_probe::direct_run()?)?
        );
        return Ok(());
    }
    if args == ["--native-glass-view-check"] {
        let _instance = instance::Instance::acquire()?;
        println!(
            "{}",
            serde_json::to_string_pretty(&native_desktop::filtered_probe::glass_run()?)?
        );
        return Ok(());
    }
    if args == ["--native-collection-check"] || args == ["--native-collection-preview"] {
        let _instance = instance::Instance::acquire()?;
        println!(
            "{}",
            serde_json::to_string_pretty(&if args == ["--native-collection-check"] {
                native_desktop::filtered_probe::collection_check()?
            } else {
                native_desktop::filtered_probe::collection_run(smoke)?
            })?
        );
        return Ok(());
    }
    if args == ["--desktop-appearance-check"] {
        println!(
            "{}",
            serde_json::to_string_pretty(&native_desktop::appearance()?)?
        );
        return Ok(());
    }
    if args == ["--desktop-position-check"] {
        println!(
            "{}",
            serde_json::to_string_pretty(&native_desktop::probe_position()?)?
        );
        return Ok(());
    }
    if args == ["--desktop-regions-check"] {
        let before = native_desktop::appearance()?;
        let instant = std::time::Instant::now();
        let regions = native_desktop::regions::Reader::default().read()?;
        if native_desktop::appearance()? != before {
            return Err("边界读取改变了原生桌面".into());
        }
        println!(
            "{}",
            serde_json::json!({"native_bounds":"passed","count":regions.len(),"elapsed_ms":instant.elapsed().as_millis(),"appearance_unchanged":true,"files_changed":false})
        );
        return Ok(());
    }
    if args == ["--desktop-icons-check"] {
        let _instance = instance::Instance::acquire()?;
        println!(
            "{}",
            serde_json::to_string_pretty(&desktop_icons::probe()?)?
        );
        return Ok(());
    }
    if args == ["--transfer-check"] {
        println!(
            "{}",
            serde_json::to_string_pretty(&runtime::drag_drop::probe_transfers()?)?
        );
        return Ok(());
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!(
            r#"桌面整理工具 0.1
  无参数启动                   进入真实桌面工作区；与 --workspace 相同
  --workspace                 多盒子工作区，保留原生桌面（盒中映射暂与原图标并存）
  --workspace-directory PATH  把指定目录作为桌面来源，验证分类工作区
  --prototype                 合成项目透明原型
  --self-draw-preview PATH     独立 D2D/DWrite 目录预览，不接管桌面图标
  --self-draw-grid-preview PATH 独立自绘散放网格，文件原地、不接管原生图标
  --preview-desktop           用户/公共桌面单盒预览
  --preview-directory PATH    指定目录单盒预览
  --smoke-test                与运行模式组合，三秒后退出
  --diagnose                  只读检查桌面宿主及显示器
  --running-status            只读检查已运行工作区的窗口、宿主和托盘状态
  --desktop-icons-check       短时隐藏并恢复系统图标，检查启停/退出守卫
  --icon-guard-check          短时隐藏/恢复，结束自建测试进程验证异常退出保护
  --blank-input-check         隔离窗口/模拟图标检查双击显隐和单项恢复菜单
  --blank-desktop-check       短时真实显隐/恢复；不注入鼠标、不重启桌面宿主
  --shell-items-check         只读枚举系统桌面项目并检查其图标和资源释放
  --desktop-view-check        只读检查 Explorer 桌面视图接口
  --desktop-appearance-check  只读记录原生图标颜色、字体、样式、数量与选择
  --desktop-position-check    在原坐标验证原生定位接口，不改变文件
  --desktop-regions-check     只读验证原生图标完整区域，不改变桌面
  --native-filter-check       独占夹具验证系统过滤视图与宿主隔离，不替换真实桌面
  --native-filter-preview     桌面层原生控件试验，只显示可丢弃临时样例；可加 --smoke-test
  --native-system-view-check  独占只读系统项目过滤试验，自动退出；不代表壁纸兼容
  --native-direct-view-check  独占只读直接 DefView 试验，自动退出；不替换真实桌面
  --native-glass-view-check  独占只读 DWM 宿主/alpha 试验，自动退出；不替换桌面
  --native-collection-check  独占只读原生多来源集合试验，仅工程夹具，自动退出
  --native-collection-preview  持续只读预览系统项目和工程夹具，×/--quit 退出；可加 --smoke-test
  --native-check              检查原型几何/资源/窗口重建
  --dialog-check              检查真实表单的模拟 DPI、滚动可达性与资源释放
  --dialog-preview            依次预览命名/设置/规则窗口，不保存任何更改
  --legacy-layered-input      单盒诊断：旧 alpha=1 输入方案，默认采用完全透明输入表面
  --workspace-check           使用本次独立夹具检查完整工作区；须指定测试配置
  --free-layout-check         使用本次独立夹具检查视图及自由布局；须指定测试配置
  --icon-check PATH           只读检查系统图标与资源释放
  --transfer-check            仅在工程 test/output 夹具内验证复制/移动及混合链接
  --scan-directory PATH       输出目录快照
  --quit                      正常退出已有实例
  --config PATH               配置路径，必须放在参数末尾
标题拖动；边缘缩放；−/+ 折叠；Ctrl 多选；空白框选；双击真实项目系统打开。
右键调整透明度/穿透。工作区右键创建/重命名/映射目录/手动归属，× 移除盒子；文件不删除。
原型和单盒预览的 × 退出。工作区请从菜单退出或用 --quit。
托盘提供设置、显隐、启停和退出；默认 Ctrl+Alt+D 显隐盒子；分层设置中可修改/清除/恢复快捷键及配置开机启动。
"#
        );
        return Ok(());
    }
    if args.len() == 2 && args[0] == "--icon-check" {
        let path = std::path::absolute(&args[1])?;
        let result = diagnostics::probe_file_icon(&path)?;
        println!("{}", serde_json::to_string_pretty(&result)?);
        if !result.nonempty
            || result.gdi_after > result.gdi_before
            || result.user_after > result.user_before
        {
            return Err("图标像素或资源检查失败".into());
        }
        return Ok(());
    }
    if args.len() == 2 && args[0] == "--scan-directory" {
        use crate::application::ports::FileCatalog;
        let root = std::path::absolute(&args[1])?;
        let snapshot = crate::infrastructure::catalog::FsCatalog.scan(&root);
        println!("{}", serde_json::to_string_pretty(&snapshot)?);
        return Ok(());
    }
    if args == ["--workspace"]
        || args == ["--workspace-check"]
        || args == ["--free-layout-check"]
        || (args.len() == 2
            && matches!(
                args[0].as_str(),
                "--workspace-directory" | "--workspace-check" | "--free-layout-check"
            ))
    {
        let native_check = matches!(
            args[0].as_str(),
            "--workspace-check" | "--free-layout-check"
        );
        if !region_input {
            return Err("--legacy-layered-input 仅用于单盒诊断".into());
        }
        if native_check && config_path.is_none() {
            return Err("原生工作区检查需要用 --config 指定测试配置路径".into());
        }
        // Legacy diagnostic PATH arguments remain accepted, but diagnostics
        // always own their generated data. Normal workspace roots are unchanged.
        let roots = if native_check {
            Vec::new()
        } else if args.len() == 2 {
            vec![std::path::absolute(&args[1])?]
        } else {
            shell::desktop_roots()?
        };
        let _instance = instance::Instance::acquire()?;
        return runtime::workspace::run(
            roots,
            smoke || native_check,
            native_check,
            config_path,
            args == ["--workspace"],
        );
    }
    let standalone = args.len() == 2
        && matches!(
            args[0].as_str(),
            "--self-draw-preview" | "--self-draw-grid-preview"
        );
    let preview = if args == ["--preview-desktop"] {
        Some(runtime::PreviewOptions {
            desktop_grid: false,
            roots: shell::desktop_roots()?,
            title: "桌面文件 · 分类预览".into(),
            classify: true,
        })
    } else if args.len() == 2 && (args[0] == "--preview-directory" || standalone) {
        let root = std::path::absolute(&args[1])?;
        let title = format!(
            "目录 · {}",
            root.file_name()
                .unwrap_or(root.as_os_str())
                .to_string_lossy()
        );
        Some(runtime::PreviewOptions {
            desktop_grid: args[0] == "--self-draw-grid-preview",
            roots: vec![root],
            title,
            classify: false,
        })
    } else {
        None
    };
    if preview.is_none()
        && args.iter().any(|a| {
            !matches!(
                a.as_str(),
                "--prototype" | "--smoke-test" | "--native-check"
            )
        })
    {
        return Err("未知参数，使用 --help 查看运行方式".into());
    }
    let _instance = instance::Instance::acquire()?;
    runtime::run(
        smoke || args.iter().any(|a| a == "--native-check"),
        args.iter().any(|a| a == "--native-check"),
        preview,
        config_path,
        region_input && !standalone,
        standalone,
    )
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}
