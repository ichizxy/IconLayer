# IconLayer

IconLayer 是用 Rust 编写的 Windows 桌面图标管理工具。把常用项目放进 Dock，把散落的图标按规则分到收纳盒，或将一个标签页直接映射到项目文件夹，在桌面上浏览和管理文件。

<p align="center">
  <img src="doc/images/day.png" width="49%" alt="白天主题：工作标签页与底部 Dock">
  <img src="doc/images/night.png" width="49%" alt="黑夜主题：图库标签页与底部 Dock">
</p>

## 先试用，再接管桌面

在 Windows x64 上安装 Rust stable（MSVC 工具链，支持 Edition 2024）、Visual Studio 的「使用 C++ 的桌面开发」工作负载和 Windows SDK。在仓库根目录用 PowerShell 运行：

```powershell
rustup component add rust-docs
.\构建.cmd exe
.\dist\IconLayer.exe --preview-motion
```

[动效预览](src/tools/Motion.md)使用示例图标和背景，不接管系统桌面。关闭预览后，双击 `dist\IconLayer.exe` 进入正式桌面。在桌面空白处按住 `Alt` 点右键，从 **桌面管理** 新建收纳盒或 Dock。要回到 Windows 原有桌面，在托盘菜单选择 **退出并恢复桌面**。

| 构建方式 | 启动文件 | 设置与布局 |
| --- | --- | --- |
| `.\构建.cmd exe` | `dist\IconLayer.exe` | `%LOCALAPPDATA%\IconLayer` |
| `.\构建.cmd portable` | `dist\IconLayer\IconLayer.exe` | 程序目录下的 `config` 和 `data`，迁移时复制整个目录 |

升级前先退出旧版并备份数据目录。新版会按需升级收纳记录，写入映射和列宽后请勿用旧版覆盖。若异常退出后系统图标未恢复，用原来接管桌面的程序执行 `--restore`。

## 收纳图标，还是浏览真实目录？

**普通收纳页**只改变图标的归属和排列，不移动磁盘文件。右键收纳盒，选择 **自动收纳…**，按优先级设置条件和目标页。先看预览，再选 **保存并整理**；只想处理今后的文件时，选择 **只保存** 并开启 **自动收纳新增项目**。手动移出的图标不会被下一批规则立即收回。

**映射页**直接显示本地目录。右键收纳盒标题，选择 **当前页文件夹 → 映射文件夹…**。原有收纳内容会保留，解除映射后重新显示。映射页不接收自动收纳。

![画册标签页内浏览交付文件：路径导航、五列详细信息与选中的图片](doc/images/folder.png)

每个标签页都可单独设置 **在盒内打开文件夹**、**允许浏览上级目录**、**允许修改文件**，三项默认开启。只想查阅资料时，建议关闭后两项。普通页也可以双击文件夹图标临时进入，点主页回到原来的图标。

> 浏览目录时，重命名、删除和粘贴会修改真实文件。桌面存档记录布局、映射入口和已测大小等信息，不备份文件内容。解除映射不会删除目录。

### 常用操作

| 想做什么 | 操作 |
| --- | --- |
| 切换视图 | 指向收纳盒，用 `Ctrl + 滚轮` 双向循环切换详细信息、单列列表、多列列表和不同大小的网格图标。 |
| 查看文件属性列 | 右键选择 **布局 → 详细信息**。用 **显示列** 选取名称、修改日期、类型、扩展名和大小；**显示表头** 可单独开关。 |
| 调整排序和列宽 | 单击表头排序，再点反转；拖动表头右侧分隔线调宽，`Esc` 取消拖动。排序和列宽按标签页保存，窄窗口用 `Shift + 滚轮` 横滚。 |
| 打开或改名 | 单选后，点行内空白或其他信息列打开；再点名称文字、快速双击名称或按 `F2` 改名。长名称在输入框内横向滚动。 |
| 浏览目录 | `Alt + ← / →` 后退或前进，`Alt + ↑` 上一级，`F5` 刷新，`Esc` 回主页。 |

## 代码架构

[Cargo 工作区](src/Cargo.toml)包含一个 Windows 宿主和五个库。宿主负责读写系统、接收消息和绘制；库根据输入计算下一步动作和界面状态。下图箭头表示直接依赖。

```mermaid
flowchart TD
    H["icon-layer · Windows 宿主"] --> D["desktop-core · 桌面模型"]
    H --> S["desktop-settings · 设置与规则"]
    H --> F["file-policy · 文件操作策略"]
    H --> K["icon-kernel · 命令与会话"]
    H --> U["ui-core · 界面基础"]
    D --> K
    D --> U
    S --> K
    S --> U
    F --> K
```

| 修改目标 | 从哪里读起 |
| --- | --- |
| 启动、窗口消息、系统交互 | [main.rs](src/src/main.rs) 分派启动模式；[window.rs](src/src/window.rs) 和 [State](src/src/window/state.rs) 协调输入、Shell、后台任务与重绘。 |
| 选中、双击、拖动 | [icon-kernel](src/src/icon_kernel/lib.rs) 是零依赖的 `no_std` 库，负责命令、事件、会话和刷新策略；[鼠标输入](src/src/window/state/mouse.rs)将窗口事件接入内核。 |
| 图标布局、排序、自动收纳 | [desktop-core](src/src/desktop_core/lib.rs) 计算布局和命中区域；[shelf](src/src/desktop_core/shelf.rs) 管理标签页、成员、收纳计划与持久化格式。 |
| 偏好、规则与外观 | [desktop-settings](src/src/desktop_settings/lib.rs) 管理设置与收纳条件；[ui-core](src/src/ui_core/lib.rs) 提供主题、几何和动效，由[宿主渲染层](src/src/render.rs)绘制。 |
| 文件操作 | [file-policy](src/src/file_policy/lib.rs) 判断命名、剪贴板、拖放和删除等操作的条件；[目录操作入口](src/src/window/browser/files.rs)在执行前复核目录与对象身份。 |

### 一个映射页如何更新

1. **订阅目录。** [目录服务](src/src/window/browser/source.rs)在后台枚举，按路径和目录身份复用快照与非递归监听。切换目录后，上一代请求的迟到结果不会覆盖新页面。
2. **显示可见行。** [视图投影](src/src/window/browser/view.rs)把快照转成收纳盒布局，只为可见项请求图像。绘制和名称点击判断共用[文字布局](src/src/render/containers/typography.rs)，避免把整列空白当成名称。
3. **补齐文件夹大小。** [后台计算](src/src/window/folders.rs)优先处理可见行，目录变化时复用未变分支。[共享索引](src/src/window/folders/cache.rs)上限为 8 MiB；重启后用 [USN 日志](src/src/window/folders/journal.rs)核对离线变化，无法确认时在后台重算相应根目录。
4. **保存与恢复。** [收纳记录](src/src/desktop_core/shelf/codec.rs)保存入口、开关和列宽；[桌面存档](src/src/window/archives.rs)不复制目录树。旧档中的大小估算值显示为 `≈`，核实后才参与排序。

## 开发与验证

```powershell
# 首次准备依赖；内核检查使用离线缓存
cargo fetch --locked --manifest-path src/Cargo.toml
.\src\tools\Test-Kernel.ps1

# Windows 宿主：目录浏览、重命名与收纳交互
cargo test --locked --manifest-path src/Cargo.toml -p icon-layer -- window::browser:: window::rename:: window::containers:: --test-threads=1
```

<details>
<summary>重新生成 README 截图</summary>

在 Windows 上运行以下测试。程序在隔离桌面中渲染示例数据，将三张 PNG 写到输出中 `README:` 指向的目录。检查画面后，将图片复制到 [doc/images](doc/images)。

```powershell
cargo test --locked --manifest-path src/Cargo.toml -p icon-layer -- window::browser::tests::readme_screenshots --ignored --exact --nocapture --test-threads=1
```

</details>

更多模块边界、存档兼容规则和验收场景见[开发计划](doc/开发计划.md)。
