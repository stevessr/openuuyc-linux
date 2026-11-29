# 验收与回归

## Linux / niri

1. 在 niri 登录会话中运行 `niri msg --json windows`，确认有至少两个真实窗口。
2. 不安装私有拓展时，使用已授权 OpenUUYC 主控连接，进入“高级设置 → 远端窗口”：
   应看到拒绝响应，不得泄露任何窗口标题。
3. 在被控端运行 `sh extensions/window-control/install-linux.sh install`；不依赖 sudo、
   /dev/uinput 或现有 vkms；重连主控并刷新窗口列表。
4. 选择不同工作区的窗口，验证 niri 本地焦点改变；被控端关闭窗口后再选择旧
   条目，应收到拒绝而不是选择新窗口。检查窗口标题中 Unicode 与换行字符。
5. 被控端断开/撤销许可/卸载拓展，已打开的远控端不能再查询或聚焦窗口。
6. 断开连接，主控此前缓存的列表应清除。未配 `NIRI_SOCKET` 的 Linux 会话应
   返回“不在 niri 会话”而非默默控制 XWayland 窗口。
7. 点某个窗口的「尺寸」，菜单应列出该窗口所在输出的分辨率（旋转输出上是旋转
   后的宽高）加窗口当前尺寸。选一个不同尺寸，窗口应立即变成该大小，列表里的
   当前尺寸跟着变；被观看的窗口源在 1 秒内以新分辨率上报。
8. 对全屏/最大化或固定尺寸的窗口选尺寸，应显示错误回执并保留窗口行，不能
   显示成功或清空列表。

## Linux / X11

1. 在 Xorg 会话中打开两个普通顶层窗口（例如 xterm 与 xmessage），主控
   「高级设置 → 远端窗口」应列出它们；选择应切换焦点。
2. 用「尺寸」把窗口改成清单里的一个分辨率。窗口管理器支持 EWMH 时应一次成功；
   不支持时会退回直接改客户区。改完全屏/最大化窗口应报错而不是假成功。

## Windows

1. 以普通用户执行 `install-windows.ps1 -Action Install` 并重启 OpenUUYC。
2. 被控当前登录用户桌面打开记事本与文件资源管理器，主控查询列表并尝试激活；
   Windows 前台锁限制下可以报错，不允许强行绕过锁定。
3. 关闭目标窗口、切换用户/锁屏和卸载拓展后重试，应失败且不会提权。
4. 从官方 UU 客户端连接时仍按原来协议工作；此私有消息不应被发给官方客户端。

## 自动化

- `cargo test --locked --lib window_control` 测试协议编解码、非法动作、缺失
  权限、尺寸范围与旧版对端兼容（不需要真实 niri）。
- 真实桌面回归（需要 niri 会话，会临时打开并关闭一个 kitty 窗口）：
  `cargo test --lib platform::linux::window_control::tests::niri_resize -- --ignored --nocapture`。
- 真实桌面回归（需要 X11 显示与一个已映射窗口）：
  `DISPLAY=:99 env -u WAYLAND_DISPLAY -u NIRI_SOCKET cargo test --lib platform::linux::window_control::tests::x11_resize -- --ignored --nocapture`。
- `cargo test --locked --lib stream_control::window_extension` 覆盖请求拒绝、超时清缓存、忽略迟到回执、并发断线清理待发命令；且 CONTROL 关闭时即使 TEXT 仍开也不再
  发送新命令。
- PR 的 Linux deb 工作流覆盖 Linux 构建，Windows 专项工作流执行
  `cargo check --locked --lib` 和 `cargo test --locked --lib window_control`。
- GitHub Actions 的通过只证明编译/合成测试；真正的远程窗口切换还需两台实体
  设备与实际 WebRTC/UU 协议连接验收。
