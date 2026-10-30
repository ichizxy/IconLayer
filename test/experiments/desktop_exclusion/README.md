# 桌面项目排除机制实验

这是测试程序，不接入生产工作区。通过 Cargo example 独立构建；源代码都在本目录，输出在 `test/output/desktop-exclusion-*`。

## 运行

2026-10-30 预览重绘/关闭修正：用户实际框选时发现图标底色块、围栏错位，以及点击关闭失效。背景已从 `NM_CUSTOMDRAW/CDDS_PREPAINT` 叠画改为一次生成的底图，由 `LVS_EX_TRANSPARENTBKGND` 的父窗口 `WM_PRINTCLIENT` 请求提供，保留调用方的裁剪与坐标原点；原生项目与框选共用同一背景来源。宿主由 STATIC 控件改为标准窗口类，显式处理 `SC_CLOSE` 和 `WM_CLOSE`，消息泵每批最多 128 条，避免持续消息使退出检查饥饿。预览检查实际发送 `SC_CLOSE`，不再只靠超时退出。

新版自动预览/关闭检查退出 0，`test/output/native-fence-preview-1793349145623/closed.json` 确认原桌面快照相同。Computer Use 尝试抓取窗口时先后返回 `FrameArrived timed out` / `window capture timed out`，没有完成代理的实际鼠标测试；随后用户明确反馈“人工测试正常”，记为本次预览的用户人工验证。未因此扩大为真实桌面壁纸、多屏、长期资源或生产去重验收。

查看可见效果：`./test/experiments/desktop_exclusion/preview.ps1`。窗口展示框内两个、框外一个原生 Shell 项目；底图是测试渐变，围栏使用常量 alpha 混合，图标/文件名/选择仍由 Windows 绘制。可以单击、框选和右键查看，标题栏 × 关闭，最长 10 分钟自动退出。双击打开的也是本次新建的测试文件或文件夹。该窗口仅用于视觉比较，没有整组拖动、折叠、滚动或真实壁纸集成。

`cargo run --example desktop_exclusion_probe -- --preview-check` 会自动显示并关闭，检查三个实际图标均有像素、窗口可见、框内数量和原桌面前后状态。2026-10-30 已执行成功，证据 `test/output/native-fence-preview-1793348748560/`；图片是自有控件打印结果，不能当作桌面合成验收。普通 `--preview` 的证据放在新的 `native-fence-preview-*` 目录。

在工程根目录执行：

```powershell
./test/experiments/desktop_exclusion/run.ps1
```

默认执行 fmt 检查、该 example 的 Clippy，以及 Debug / Release 两种构建；每个进程重复四种实验两轮。单个测试进程超过 90 秒时，脚本只终止它自己创建的测试进程。可用 `-Configuration Debug` 或 `Release` 缩小范围。

也可以直接运行 `cargo run --example desktop_exclusion_probe`。这种方式没有外部超时保护。

## 实验范围

| 实验 | 实际调用与检查 |
| --- | --- |
| 从视图移除 | 对自有 DefView 和其 ExplorerBrowser 宿主分别调用 `SHShellFolderView_Message(SFVM_REMOVEOBJECT)`；检查返回值、项目数量、PIDL 是否仍在、选择集合、Refresh 后集合。不能只凭返回值认定成功。 |
| 选择性绘制抑制 | 子类化自有 DefView，在 `NM_CUSTOMDRAW` 按项目跳过绘制；比较目标/邻居像素，测试普通选择和 `LVN_ITEMCHANGING` 门控、自有窗口鼠标消息、命中查询、刷新后的重建及解除拦截。 |
| 屏外停放 | `IFolderView::SelectAndPositionItems` 把一个项目放到 `(-10000,-10000)`；检查图像、选择、刷新、自动排列和恢复。 |
| 原生图标配围栏背景 | 在自有 Shell 绘制回调中画背景，同一个原生项目定位到背景内；检查项目数量、项目边界、原生命中、背景/图标像素、刷新及恢复。 |

选择性绘制实验参考 Windhawk 的“按项目拦截绘制和输入”思路，**没有复制、加载或测试其 GDI hook，也没有向 Explorer 注入 DLL**。这里用同进程 `NM_CUSTOMDRAW` 验证机制与边界，不能据此声称 Windhawk 注入在当前系统上成功或失败。

使用三个新建测试文件。所有窗口修改前核对 PID，拒绝其他进程的窗口；传递 PIDL、RECT、命中结构的消息只发往自有窗口。原生 Explorer 仅通过 COM 读取前后项目身份、坐标、选择和文件夹标志，差异会使测试退出失败，不会自动回滚用户并发操作。文件内容逐项核对保持，测试目录保留用于复查。

图片来自自有原生控件的 `WM_PRINT`，宿主窗口放在屏幕外。它们证明原生控件的离屏绘制结果，不证明真实壁纸合成、DWM 层序、物理鼠标/键盘手势或多屏 DPI 兼容。选择测试通过 COM 逐项选中，不模拟全局 Ctrl+A，也不执行删除、打开或 OLE 文件操作。

`harness_completed=true` 只表示实验执行和原桌面/夹具保持检查完成，**不表示四个候选都通过或生产问题已修复**。资源计数和每个候选的结果独立记录。详细实测结论见 `test/manual/桌面项目排除方案实验.md`。

## 参考

- [微软 SFVM_REMOVEOBJECT](https://learn.microsoft.com/en-us/windows/win32/shell/sfvm-removeobject)
- [微软 SHShellFolderView_Message](https://learn.microsoft.com/en-us/windows/win32/api/shlobj_core/nf-shlobj_core-shshellfolderview_message)：旧接口兼容性不保证。
- [Windhawk Desktop Icon Section Auto-Hide](https://github.com/ramensoftware/windhawk-mods/blob/main/mods/desktop-icon-section-autohide.wh.cpp)：选择性绘制与鼠标拦截的源码线索。
- [Frostpane 开发日志](https://protagonistlabs.app/devlog/frostpane/)：停放、刷新闪烁及退出恢复问题的产品侧记录。
