# 桌面绘制

桌面绘制接管 Windows 上的 Explorer 图标层，保留原壁纸、任务栏和 Shell 菜单。主屏支持自由摆放、对齐网格、收纳盒和 Dock；布局会保存。换组与固定不搬动原文件，真正的文件操作仍由 Windows 执行。

## 先试预览

在 Windows 上用 Rust 1.88 或更新版本，从仓库根目录运行：

```powershell
cargo run -p desktop-drawing --target-dir target/desktop-drawing-dev -- --preview
```

预览使用独立样例，不接管桌面、不读取个人布局。模型演示 `cargo run -p organizer -- smoke` 不开窗口；原型入口 `cargo run --example self_draw_desktop` 仍默认打开夹具。

## 接管与恢复

```powershell
cargo build --release --locked -p desktop-drawing
```

直接启动 `target/release/desktop-drawing.exe` 或裸 `cargo run` 会尝试接管真实桌面，不会抢占已有会话。在用版使用默认输出路径时，先把新构建放到[独立目录](docs/开发与验证.md#安全预览与复测)。

恢复原生图标：托盘 → **恢复原生桌面并退出**，或按 **Ctrl+Alt+Shift+D**。正常退出或主进程崩溃时，独立守护也会恢复原生图标。命令行查询、恢复与换版步骤见[使用指南](docs/README.md#从这里开始)。

## 开发入口

- [使用指南与源码导航](docs/README.md)：主屏手势、盒与 Dock、正式引擎入口。
- [开发与验证](docs/开发与验证.md)：独立构建、Agent 读写、无窗口及隔离验证。
- [产品与架构](docs/产品与架构.md)：整理模型、持久化与 Windows 文件操作边界。
- [上一版档案](archive/legacy-v1/README.md)：根目录 `src/` 不参与新版默认构建或运行。
