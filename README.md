# 桌面绘制

Windows 程序默认接管真实 Explorer 桌面的图标区：使用原有图标、名称和位置，支持框选、会话内重排和 Shell 右键。壁纸、任务栏和桌面文件不变。

```powershell
cargo build --release -p desktop-drawing
```

双击 `target/release/desktop-drawing.exe` 或在仓库运行 `cargo run` 开始接管。若已有接管，先在原会话按 **Ctrl+Alt+Shift+D** 恢复，新版不会抢占。

**恢复：**托盘图标 → **恢复原生桌面并退出**（图标也可能在任务栏溢出区），或按 **Ctrl+Alt+Shift+D**。退出与崩溃由独立守护恢复原生图标。

## 在不接管桌面的情况下开发

```powershell
cargo run -- --preview
cargo run -p organizer -- smoke
cargo test --example self_draw_desktop
```

样例窗口使用临时夹具；模型演示不打开窗口。原 `cargo run --example self_draw_desktop` 仍默认打开夹具，接管必须显式传入 `--takeover-desktop`。

## 入口

- [新版交接](docs/README.md)：恢复、验证和下一条实现闭环。
- [app/](app/)：正式入口；[preview/](preview/)：复用同一个 Rust 自绘引擎。
- [organizer/](organizer/)：整理模型；正式桌面已消费它的项目投影，盒子界面、Dock 和持久设置尚未接入。
- [src/](src/)：上一版，不参与新版默认构建或运行。见[旧版记录](archive/legacy-v1/README.md)。
