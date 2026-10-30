# D2D 目标恢复验证

2026-10-31，M0 绘制可靠性增量。整体需求仍未完成。

## 实现

绘制收到 windows::core::Error 携带的 D2DERR_RECREATE_TARGET 时，清除当前 CanvasCache，包括目标、画刷、字体资源和目标位图，重新合成一次完整场景。失败帧不上传；成功帧沿用原窗口上传路径。第二次失败立即返回并清理资源；其他 HRESULT 不重试，继续现有错误报告与窗口退出路径。窗口上传错误不是 D2D 目标错误，不适用此重试。没有引入后台循环、TLS 或全局资源。

依据 [Microsoft EndDraw 文档](https://learn.microsoft.com/en-us/windows/win32/api/d2d1/nf-d2d1-id2d1rendertarget-enddraw)：目标失效需要丢弃关联资源；EndDraw 已结束绘制，即使返回失败也不能重复结束同一批绘制。现有 Canvas 在 EndDraw 前清 drawing 标志，析构不会重复 EndDraw。

## 自动验证与边界

两项新增单元测试：在完整场景合成边界注入目标失效 HRESULT，下一次合成验证缓存为空、图标重新上传且没有旧目标命中，恢复帧与基准帧像素一致；选择和焦点保持。重复目标失效只尝试两次，E_INVALIDARG 只尝试一次，错误码保留。使用真实 D2D DC target 绘制，但故障是注入的，不代表实际驱动重置、远程桌面重连或设备拔插已验证。

当前软件 DIB 桥接不变，不声称 GPU 合成或性能达标。SD-01～SD-16 不因此改为已通过；M1 原生整体接管与恢复、M2 完整迁移、M3 兼容性仍需继续。

## 启动

```powershell
.\target\render-recovery\release\desktop-organizer.exe --self-draw-grid-preview test/fixtures/sample-desktop --config test/output/render-recovery/manual.json
```

普通预览只验证未注入故障时的运行；不得通过修改用户显卡、重启 Explorer/壁纸等方式未经授权强行制造故障。
## 本节点结果

247 项测试（56 单元 + 191 集成）、fmt/check、Clippy -D warnings、Release 构建通过，日志 test/output/render-recovery-verify.log。可运行版本 target/render-recovery/release/desktop-organizer.exe，SHA256：C784730DE2967206C8F3880D8F7554A96EAD2E9E39B43F8A489BB8B77608707D。

30 文件独立网格烟测退出 0，30 个项目与散放坐标，6 个可见 Shell 图源，D2D 上传 6 次、命中 30 次；--native-check 退出 0，两者错误日志空，日志在 test/output/render-recovery/。这两项为正常路径检查，目标失效证据来自上述故障注入测试，不混淆为实际设备故障。已恢复原 0A549B2A 网格预览及原配置，未改变人工待验问题对应版本。未修改系统设置或重启 Explorer/壁纸。