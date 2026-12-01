# 桌面收纳工具

新版从独立的整理模型和现有自绘桌面原型起步。收纳、固定和图标覆盖只改变应用内状态，不移动源文件，也不改系统图标。

```powershell
cargo run
cargo test -p organizer
```

裸 `cargo run` 输出可检查的模型快照和变化：入盒、固定到 Dock、恢复图标，再回到散放。这个入口不开窗、不接管桌面。

## 自绘原型

```powershell
cargo run --example self_draw_desktop
cargo run --example self_draw_desktop -- --organizer-projection
```

第一条打开原有夹具预览；第二条将同一夹具清单接到新版模型，输出项目、临时绘制 ID 与稳定身份的对应，不打开窗口。实际盒子、Dock 界面和持久保存还未接入。

已有真桌面原型仍需显式传入 `--takeover-desktop`。恢复用 **Ctrl+Alt+Shift+D** 或原会话的 `--restore-desktop`。见[原型操作与诊断](test/experiments/self_draw_desktop/README.md)。

## 开发入口

- [新版交接](docs/README.md)：开工命令、源码入口与下一条验收闭环。
- [organizer/](organizer/)：新版模型、命令、投影和安全诊断；不依赖旧版或 Win32。
- [preview/](preview/)：独立登记现有 Windows 示例，共用原自绘源码。
- [src/](src/)：上一版，源码和本地改动留在原处。仅在确需旧版时显式运行 `cargo run -p desktop-organizer -- <旧版参数>`。见[旧版记录](archive/legacy-v1/README.md)。
