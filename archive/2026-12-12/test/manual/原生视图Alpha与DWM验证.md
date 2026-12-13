# 原生视图 alpha 与 DWM 宿主验证

2026-10-30，Windows 10 Pro 22H2/19045、Wallpaper Engine、双 2560×1440/144 DPI。此页纠正早期离屏诊断的解释，并记录新的只读原生宿主试验。正式工作区继续保留 Explorer，选择性隐藏尚未启用。

## 纠正已有证据的解释

此前 `WM_PRINT` 诊断把画布填为 RGB 哨兵色，再统计空白区 RGB 是否改变。六种样式的 4096 个样本确实全部改变，但这只能证明 **RGB 没有保留哨兵值**，不能证明空白不透明。旧 BMP 用 40 字节 BI_RGB 头输出，预览中的黑色没有表达有效 alpha。

重新读取原始 BMP 字节：`test/output/filesync-20261030/styles-release.json` 引用的直接列表图，空白实际是 `0x00000000`；旧六种样式空白样本都是 alpha=0。旧直接视图同时有 1717 个 alpha=0、RGB 非零的像素（文字相关），不是可直接用于 UpdateLayeredWindow 的完整预乘图。原来的 `background_preserved=false` 是 RGB 哨兵判据，不能再作为“不透明失败”的证据；反过来也不能把零 alpha 离屏背景升级为真实动态壁纸通过。

`preview/paint/alpha.rs` 已增加零/满/中间 alpha、零 alpha 带颜色及非预乘像素统计；JSON 的 background_preserved_scope 明确旧字段只统计 RGB，新增 blank_all_zero_alpha / usable_as_premultiplied_surface。没有修补像素、抹掉黑色、重绘图标/文字或抓取桌面屏幕。

依据微软 [GDI alpha 布局](https://learn.microsoft.com/en-us/windows/win32/gdi/alpha-blending) 和 [DwmEnableBlurBehindWindow](https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/nf-dwmapi-dwmenableblurbehindwindow)：GDI 子窗口操作可能不保留 alpha；DWM API 也要求调用者保证正确像素。因此打印位图、原生 HWND 上屏和最终 DWM 合成是不同层面的证据。

## 新原生宿主

代码：`preview/glass.rs`（从 direct/ 拆出供两个候选共用）、`preview/window.rs`。`--native-glass-view-check` 创建本进程的临时顶层 popup，由桌面 WorkerW 拥有，禁用输入、不激活、不置顶、设为底层；为它配置 DwmExtendFrameIntoClientArea / DwmEnableBlurBehindWindow，再直接承载 Windows 默认 DefView。只修改自有窗口，不隐藏/过滤/改挂现有 Explorer，不执行默认命令或真实文件操作，约 3 秒退出。

`SHCreateShellFolderView` 仍由系统绘制图标和文字，执行原有三个系统项目 3→2→3 过滤/恢复、过滤后选择、回调释放、原桌面全部位置和属性不变检查。DWM 区域由调用者及时释放；本试验没有启用独立位图重绘方案。输入禁用用于避免试验激活系统项目；并非生产交互方案。

Debug 实际结果 `test/output/native-alpha-20261030/`：

| 检查 | 结果与范围 |
|---|---|
| `direct-debug.json` | 3→2→3、选择/释放、原桌面属性和位置保持；列表空白 4096/4096 alpha=0；1717 个非预乘像素 |
| `glass-debug.json` | 同一过滤/保持检查通过；顶层、禁用输入、不置顶；DWM composition / extend / blur 三个 HRESULT 均 0，composition_enabled=true |
| glass 离屏像素 | 空白 4096/4096 alpha=0；存在 2072 个非预乘像素，其中 2028 个 alpha=0 且带 RGB。这仍不是可直接贴图的完整预乘表面 |
| 真实 DWM 壁纸/文字 | 未捕获或人工确认；API 成功不是视觉通过，不据此接入正式替换桌面 |
| 用户文件/系统设置 | 未移动/删除用户文件；未重启 Explorer/壁纸或更改显示/启动项 |

最终 Release 两个命令均退出 0、error.log 均为空：direct 空白 4096/4096 alpha=0、1717 个非预乘像素；glass 空白同样全零 alpha、2072 个非预乘像素（2028 个零 alpha 带颜色），三个 DWM HRESULT 仍为 0。增加实际可见性检查后，glass 记录 host_and_view_visible=true；隐藏启动不能伪装成可见宿主试验，仍不置顶、禁用输入。证据 direct-release.json / glass-release.json / probe-summary.json；evidence-correction.json 重新统计历史六张 BMP，不篡改旧日志。

最终完整 `test/verify.ps1 -Native -Offline -ReleaseTargetDirectory target/validation`：**172 项（31 单元 + 141 集成）**、fmt/check、Clippy -D warnings、Release 与默认原生套件全部退出 0。新 alpha 单元覆盖零 alpha 背景与 GDI 文字 RGB 的不同意义；新目录快照测试和实际窗口拖动延期回归也通过。首个 172 项版本另保留 first-suite.log，补可见性检查后已重新完整验证。

正式程序 PID **73064**、4,389,376 字节、SHA256 `A7ADFC8E849D4A48D79C01249313B17FE219F7A9F596AECAB34F7D281CFCF0C5`。deployment.json / running-status.json：8 表面在原桌面宿主、不置顶、控制窗口响应；启动前/运行中原生属性相同，live-error.log 空。Explorer 55004、图标窗口 131440、77 项在套件前中后保持颜色/字体/样式/选择/可见性。正式运行没有启用 DWM 过滤候选，实际壁纸/文字的结论继续是未验证。

## 重复执行

先通过托盘退出本软件或正常 `--quit`，让独占锁空闲。此命令不保存工作区，也不启动正式原生桌面替换。

```powershell
cargo run -- --native-direct-view-check
cargo run -- --native-glass-view-check
```

脚本从 GUI exe 调用时用 Start-Process -Wait 并分别重定向输出，检查实际进程退出码。两个诊断暂不进入默认原生套件；默认套件继续检查独立工程夹具过滤。

## 人工及后续待验

- 在可视测试窗口中确认正确图标、文字/选中/阴影及壁纸实时透出；不得从黑底 BMP、alpha 计数或 HRESULT 作最终结论。当前 3 秒只读命令便于回归，交互/持久预览入口仍需完善。
- 扩大到真实文件/目录集合，但仍用工程夹具验证原生打开、右键、拖入/拖出、键盘、框选及完整项目区域。原始 Explorer 图标隐藏/恢复只能在候选能力通过后接入保护流程。
- 验证顶层底层窗口在正常应用、Win+D、混合 DPI/多屏、锁屏唤醒、桌面宿主恢复和不同壁纸启动顺序下的层级与输入。Dwm composition 变化恢复是生产接入的必需项，短时试验未代替此实现。
- 最终用户要求保持原生逻辑和颜色。不得把打印位图逐帧贴回、颜色键去黑或隐形可选图标作为已满足该要求；目前仍保留原 Explorer。
