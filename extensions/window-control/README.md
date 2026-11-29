# 私有窗口远控拓展（Windows + niri/Linux）

此拓展仅供 **OpenUUYC ↔ OpenUUYC** 使用，沿现有已建立的 WebRTC
`TEXT_DATA_CHANNEL` 发送带 `OUWC/1\0` 魔数的 JSON 消息。它不是网易 UU 官方协议；
官方客户端不会响应，不能据此宣称官方互通。它不监听额外端口，不需要管理员、root
或驱动，也不会开启新的远程登录入口。

## 现阶段提供

- 被控端：**Windows** 枚举当前桌面会话可见的顶层窗口，尝试使用
  `SetForegroundWindow` 激活所选窗口。Windows 前台锁定规则可能拒绝激活；
  Windows 被控暂不支持调整窗口大小。
- 被控端：**niri / Wayland** 通过同一桌面用户的 `NIRI_SOCKET` 与 niri IPC
  通信，执行 `Windows` 查询、`Action.FocusWindow` 和
  `Action.SetWindowWidth`/`SetWindowHeight`；使用 niri 稳定窗口 ID
  而非 XWayland 句柄。尺寸按窗口所在输出的缩放从物理像素换算成逻辑像素。
- 被控端：**X11** 复用窗口级采集的同一份顶层窗口枚举（排除 OpenUUYC 自己的
  窗口与过小/不可见窗口），用 EWMH `_NET_ACTIVE_WINDOW` 聚焦，
  `_NET_MOVERESIZE_WINDOW` 改尺寸；窗口管理器不认 EWMH 或把宽高当成窗口框时
  退回只改客户区的 `ConfigureWindow`，两次都按实际几何确认。
- 主控端：播放窗口 → 设置 → 高级设置 → **远端窗口**，刷新并选择窗口。每个
  窗口带一个「尺寸」菜单，选项是被控端所在显示器的分辨率清单（外加窗口当前
  尺寸）；点窗口本身仍然只切到前台。原有屏幕采集和鼠标/键盘注入仍然用于观看
  和操作激活后的窗口。
- 限制：**还不是独立单窗口视频流，也没有按窗口隔离输入**；窗口可能遮挡其他内容，
  显示器切换仍按 UU 的 screen-id 工作。GNOME/KDE Wayland 和 Hyprland 等非 niri
  的原生 Wayland 窗口暂不能枚举（XWayland 窗口仍可）。PICO 官方/原生客户端
  暂未加入此私有扩展。

## 推荐：使用已安装程序的跨平台命令

```text
OpenUUYC window-extension enable
OpenUUYC window-extension status
OpenUUYC window-extension disable
```

这三条命令在 Windows 和 Linux 上均可直接使用，不需要额外脚本和管理员权限。
标志写入当前用户的数据目录，现有连接需要重新请求窗口列表。以下脚本仅用于
没有安装 CLI 或需要查看具体安装行为的源码场景。

## 启用和卸载（在被控电脑本机执行）

Linux/niri（运行在桌面登录用户身份，禁止 sudo）：

```sh
sh extensions/window-control/install-linux.sh install
# 取消授权
sh extensions/window-control/install-linux.sh remove
```

Windows PowerShell（普通用户）：

```powershell
powershell -ExecutionPolicy Bypass -File extensions/window-control/install-windows.ps1 -Action Install
# 取消授权
powershell -ExecutionPolicy Bypass -File extensions/window-control/install-windows.ps1 -Action Remove
```

启用标志位于 Linux `$XDG_DATA_HOME/OpenUUYC/private-window-control.enabled`
（默认 `~/.local/share`）或 Windows
`%LOCALAPPDATA%\OpenUUYC\private-window-control.enabled`。不要从网络共享运行
安装脚本。标志由安装脚本本机创建，**单独标志不意味着已授权的远控连接**：每次执行
还需当前主机连接合法、CONTROL 输入通道已绑定且未故障；主控侧也必须保持
CONTROL 与 TEXT 通道均打开。撤销标志后下一次窗口请求会即时拒绝；命令拒绝、5 秒超时及
TEXT/CONTROL 通道断开都会清空主控端缓存。

## 调整窗口大小

列表响应里的每个窗口新增三项（旧版本对端不发送时字段缺省，主控隐藏尺寸菜单）：

- `width`/`height`：被控端当前客户区大小（X11 为 X 像素，niri 为逻辑像素
  乘以窗口所在输出的缩放，与窗口源采集分辨率一致）。
- `sizes`：主控可以请求的尺寸清单，取窗口所在显示器的分辨率（与显示器显示
  设置同一份预设，最多 64 项、单边 32..16384），再并上窗口当前尺寸；菜单按
  数值排序。

主控发送 `action = "resize"`、`window_id` 和 `size = [width, height]`。
被控端只接受当前清单里的窗口 ID，改完后重新枚举窗口，把**实际**尺寸放进成功
回执的 `windows` 里；窗口管理器/客户端拒绝时返回 `ok = false` 和错误文本，
不伪造成功。主控收到成功回执后请求一次官方 SimpleAction 22，让屏幕目录里的
窗口源分辨率立即跟上，而不是等被控端 1 秒定时刷新。

反方向也成立：被控端本机把窗口拖大／缩小，或应用自己换分辨率、切全屏时，宿主在
下一次目录刷新（1 秒内）发现窗口源尺寸变了，会按新尺寸重建该轨道的采集，主控
画面跟着变，不需要重连或手动刷新。

X11 先发 EWMH `_NET_MOVERESIZE_WINDOW`（StaticGravity，只带宽度/高度标志），
再按实际几何确认；窗口管理器把宽高当成窗口框或完全不认这条消息时退回
`ConfigureWindow` 只改客户区。niri 发 `SetWindowWidth`/`SetWindowHeight`
的 `SetFixed`，再轮询实际尺寸。两边最终没达到目标都明确报错，并带上当前尺寸。

## 安全边界

- 默认关闭；列表/聚焦/调整大小操作均在被控主机上检查启用状态和现有会话输入许可。
- 拒绝未识别 action、越界/伪造 ID、失效窗口；调整大小只接受当前清单里的窗口 ID
  和 32..16384 的边长。请求/响应最大 128 KiB、最多 64 个窗口，ID 最长 40 字节，
  标题/应用名分别最多 160/96 个 Unicode 字符，错误文本最多 240 字符。
- niri IPC 不使用 shell，不执行远端传入的命令；Windows 不提升进程权限，不进行
  注入、模拟 Secure Desktop 或绕过操作系统的前台限制。
- **这不是按窗口隔离的安全沙箱**：已有桌面键鼠控制权限仍可以操作其他程序。
  远端可写文件的用户也可能改写该用户的启用标志，所以不要把标志当作独立身份验证；
  必须依赖已授权的 UU 会话和被控端自身访问许可。
- 不提供无人值守提权或 Windows 登录界面窗口枚举。强安全隔离的单窗口投屏需另做
  portal 级选择授权、窗体采集与窗口几何映射；不能简单对桌面画面裁剪代替。
