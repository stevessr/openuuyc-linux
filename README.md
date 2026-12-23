# OpenUUYC

![OpenUUYC](assets/banner.png)

OpenUUYC 是用 Rust 编写的 UU 远程第三方客户端，支持 Windows 和 Linux，支持主控、被控和远程协助。

后续计划支持 Linux 等其他平台，移植工作请先通过 [Issue](https://github.com/djkcyl/openuuyc/issues) 沟通。

## UU 官方远程终端（主控端，实验性）

本仓库现在额外提供 **作为主控端** 访问已绑定 UU Windows/macOS/Linux 被控机 Shell 的终端协议入口。该入口与「本机终端会话」以及桌面画面串流相互独立，使用 UU 的连接类型 8 和 BINARY_DATA_CHANNEL 上的 TERM v1 帧，而不是在本机启动一个 Shell。被控设备必须已经登录、在线并在自身设置中允许远程终端；不会自动夺取另一位主控的连接。

```bash
# 列出绑定设备，复制精确的别名或设备 ID
OpenUUYC devices
# 交互式列出对方已有的会话，选择接回或新建（0 新建，r 刷新，q 退出）
OpenUUYC remote-terminal '工作电脑' --pick
# 只打印会话清单，不接入
OpenUUYC remote-terminal '工作电脑' --list
# 新开一个远程 Shell
OpenUUYC remote-terminal '工作电脑'
# 接回列表中编号 17 的会话
OpenUUYC remote-terminal '工作电脑' --attach 17
```

`--handle` 是旧版命令行兼容选项：按固定句柄打开，远端没有该句柄时新建。官方主机并不识别按设备 ID 算出来的句柄，图形界面也不再用它来「接回上次的 Shell」；要接回已有会话请用 `--pick` 或 `--attach <id>`，不带这些参数则始终新建。

终端连接按官方 `kind=8` 纯数据流程建立：SDP 只保留 SCTP 数据通道，不协商音视频 m-line；控制握手里 `openuuyc_audio_control` 以及批注、显示几何、诊断、拖放等桌面开关都为 0。因此打开远端终端不会拉起完整桌面推流，也不会占用视频编码/采集。

官方 Windows 4.46 被控端实测通过（会话清单、新建 PowerShell、回显、`exit` 退出码、接回已有会话）。为此修正了三处与官方实现不一致的地方：

- `BINARY_DATA_CHANNEL` 同时承载官方 TERM 帧和 OpenUUYC 诊断扩展。之前诊断处理器独占了这条通道的 `on_message`，把 `TERM` 帧当无关数据丢掉，于是 OPEN/LIST 永远等不到回复。现在诊断处理器先按 `TERM` 前缀把终端帧转交终端接收端，诊断包仍走原来的 `OUDIAG01` 解码。
- `ListSessionsReq` 按官方主控的写法使用**会话编号 0 + 空负载**；旧代码编造的请求编号不是远端认识的会话，官方主机直接忽略。
- `Open` 负载按官方 `OpenPayload` 带上必填的 `shell`（Windows 为 `powershell`，macOS 为 `zsh`）以及 `cols`/`rows`/`option`。官方主机用严格的 kotlinx JSON 解码，缺少必填字段会直接丢弃请求。

设备列表的「其他设备使用」也按官方 `participants_info` 语义修正：参与者 JSON 只有 `client_id`/`device_id`/`alias`/`platform`/`user_join_type`/`controlled_time`/`app_flag`，没有 `kind` 字段；本机打开的终端连接同样会以**本机 device_id** 出现在被控设备的参与者里。现在只把 `device_id` 不等于本机的参与者算作「其他设备」，因此自己正在用的设备不会再显示成「其他设备使用」，接管确认与「终端」按钮也不会被自己的连接挡住。

Linux/macOS 的交互式入口使用系统 TTY 原始模式，支持 ANSI 输出、Ctrl+C（发送给远端）、终端尺寸变更；按 **Ctrl+]** 分离而不结束远端 Shell。关闭终端窗口同样只是分离，远端 Shell 继续运行，下次可以从会话清单里接回。Windows 控制端目前使用本地标准控制台的行输入模式。网络异常/终端输出队列溢出时客户端报错退出，不静默丢弃终端输出；命令输入和远端屏幕内容不会写入诊断日志。普通退出发送非破坏性的 DETACH 而不是会杀死 Shell 的 CLOSE。

**状态限制：** 已在真实官方 Windows 4.46 被控端上验证：`--list` 能读到主机分配的会话（例如 `session1`/`session2`，编号带高位、非 0）、新建 Shell 得到 PowerShell、命令回显、`exit` 返回退出码、以及 `--attach <id>` 接回已有会话并重放当前屏幕。尚未验证 macOS 被控端、断线后的会话恢复、以及图形界面点击后在系统终端里打开这一步的实机效果；不同 UU 客户端版本对 OPEN_RESP、会话编号及 TERM 的行为可能不同，不能把本地单测当作官方互通测试。命令行入口 `remote-terminal <设备> --pick` 在 Linux 系统终端或 Windows 独立控制台中运行（Windows 终端交互暂为行输入模式），接回时传 `--attach <id>`，新建时不带该参数；远端不回应清单请求时（部分主机未实现 `ListSessionsReq`）界面会提示可以直接新建，不会一直等到超时。设备详情页的「终端」入口由另一套主控端终端服务提供（见下文「主控终端」），与 `remote-terminal` 命令行路径共用同一条 `kind=8` / TERM v1 协议。

## 上游同步（2026-12-18）
本次纳入 DoyoDia/linux-port 的 v1.0.2-beta.20 代码；现有 fork 终端仍需显式授权，且本机会话授权独立。Linux 运行时验证请以本 fork 的测试结果为准。

### 上次同步（2026-12-07）

本分支同步 [DoyoDia/openuuyc-linux](https://github.com/DoyoDia/openuuyc-linux) 的 `15c5d18`（协议基线 `4.50.0.6652` / SDK `V4.16.1`），保留本 fork 的 PICO、OpenXR、窗口级采集、远程终端及 Linux 性能扩展。

- 上游新增 Windows 多设备共享/独立窗口选项；Linux 仍采用每设备独立窗口。
- Linux 登录界面被控可在「设置 → 启动」安装 `openuuyc-host.service`。上游实现仅支持 deb / AUR 包与 GDM X11 登录界面，以非 root 的 `openuuyc` 用户运行；登录界面仅提供画面和键鼠，登录后原会话断开并交给桌面控制中心。此 fork 的实际硬件兼容性仍需验证。
- 休眠恢复：新增跨休眠会话作废与 NVIDIA 控制中心唤醒重启逻辑。
- 显示器清单支持延迟枚举模式，保留本 fork 的窗口级源；Windows 采集使用上游帧节奏调度，Linux 继续使用独立采集线程及最新帧邮箱。
- 新增编码重配置恢复、ICE 选中路径与传输速率统计，并更新 Linux 发行包和文件传输逻辑。

## 下载与使用

从 [Releases](https://github.com/djkcyl/openuuyc/releases) 下载 Windows x64 客户端，扫码或短信登录后连接设备，支持 UU 官方客户端；无需登录也可在登录页开启“接受远程协助”。

最新稳定版为 [v1.0.1](https://github.com/djkcyl/farwing/releases/tag/v1.0.1)。

最新测试版为 [v1.0.2-beta.10](https://github.com/djkcyl/farwing/releases/tag/v1.0.2-beta.10)。取消 CPU 软解的单窗口与 1080p 上报上限，支持多窗口及最高 4K 协商；loss 改为恢复前的接收丢包率，并修复恢复清理漏计及暂停后累计清零。

接收测试版更新提醒：在“关于”中开启“允许测试版”（默认关闭）。

**从 alpha.6 或更早版本升级需重新登录，设备 ID 会改变，旧设备条目需手动删除。**

## 能力表

以下对应 **Windows x64** 上的能力。功能取决于双方能力、权限与当前账号权益：普通连接和远程协助由主控同步其当前登录账号的权益；购买和续费通过 UU 远程官方客户端办理。Linux 的能力见下面的[功能矩阵](#windows--linux-功能矩阵)。

| 功能 | 主控端 | 被控端 | 说明 |
| --- | --- | --- | --- |
| 同账号远程连接 | 支持同时连接多台设备 | 支持 | 本机在连接设置中开启“允许被控” |
| 设备 ID / 验证码协助 | 支持主动连接，也能直接点开邀请链接 | 支持账号及游客协助 | 随机 / 自定义密码、本机确认；主控支持最近连接和收藏，对方分享的 `uuremote://external/assistance?...` 链接会拉起本程序并填好设备 ID 与验证码 |
| 画面传输 | 接收与播放 | 采集与编码 | H.264 / H.265 / AV1、真彩及 HDR，可调画质、码率和帧率（最高 165 FPS）；AV1 与 SDR 自动 10 位需双方 OpenUUYC 支持 |
| 编解码 | DXVA11 硬解 / Rust 软解 | NVENC、AMF、QSV 硬编 / Rust H.264 软编 | 可选格式与显卡首选；软解支持 H.264 / AV1、最高 4K 协商，可同时播放多个窗口，实际流畅度取决于 CPU 性能和画面负载 |
| 键鼠与触摸 | 键盘、鼠标及触摸屏控制 | 键鼠及原生触摸接收 | 相对/绝对鼠标、组合键、光标同步；播放窗口可独立暂停远程输入，不影响同设备其他窗口；niri 被控会把触摸设备临时映射到正在观看的屏幕（窗口源按窗口在输出里的位置换算坐标），原生多点；会话结束或断开后恢复原映射，`OPENUUYC_NIRI_TOUCH_REMAP=0` 可退回单指模拟；官方被控单指模拟左键；可选 125 / 500 / 1000 Hz 鼠标节流（默认关闭） |
| 多显示器与显示设置 | 切屏、多窗口、本地比例拉伸、分辨率及 DPI 调整 | 多屏采集与设置接收 | 屏幕标签可拖出独立窗口；本地比例拉伸不修改远端分辨率，物理设置按目标支持的配置应用 |
| 虚拟屏、超级屏与无屏接管 | 支持操作远端 | 支持 | 需安装显示驱动；自动兜底屏断线保留，其他可用屏幕接入后回收 |
| 桌面声音 | 播放与远程音质调整 | 采集与发送 | 默认或指定设备，设备变化后恢复；PICO 使用立体声 Opus，新配置默认 256 kbps，低延迟通路用 Opus PLC 掩蔽短时缺包，欠载后扩缓冲并在稳定时逐级回收；桌面 Opus 按带宽自适应降码率，网络稳定后逐级恢复；支持 64 / 128 / 192 / 256 kbps，远程调音质需双方 alpha.6+ |
| 仅音频连接 | 支持 | 支持 | 默认 256 kbps，提供波形、电平、网络 RTT、精简模式，可恢复画面 |
| 麦克风与虚拟声卡 | 选择麦克风、调整音质并发送 | 虚拟扬声器及远程麦克风接收 | 被控端需选装虚拟音频驱动，可配置默认音频设备切换策略 |
| 剪贴板与文件拖放 | 支持 | 支持 | 文字、富文本、图片及文件复制；OpenUUYC 双端支持双向拖放，与官方端连接时使用其支持的发送方式 |
| 独立文件传输 | 支持 | 支持官方 Windows / Android / iOS 收发 | 目录浏览、收发、文件管理及暂停续传；被控端需登录 Windows |
| 主控终端 | 支持（尚未与真实对端联调） | 对端需开启终端许可 | 设备详情「终端」列出对端的 shell，可新建或接入，接入窗口跑在系统终端里，关窗只断开这一端、远端 shell 保留；命令行是 `terminal --device <名称>` / `--device-id <ID>`；观看窗口开着时不可用 |
| 端口转发 | 支持 | 支持 | TCP 与官方互通；UDP 需两端 OpenUUYC，复用可靠通道；被控需开启许可 |
| 被控终端 | 不提供 | 支持（需开启许可） | 手机端 UU 的「终端」连接：shell 以当前用户身份跑在 pty / ConPTY 上，断线保留、重连能接回；侧边栏「终端会话」页可查看和结束会话，Linux 上还能在本机新建、用系统终端接上，本机开的会话默认不对主控可见 |
| 批注与指示工具 | 支持发送 | 支持接收 | 画笔、形状、撤销重做、白板、激光笔和鼠标指示；被控端需登录 Windows |
| 远程电源操作 | 开机、关机和重启 | 关机、重启、远程开机设置与局域网唤醒协助 | 提供有线网卡检查/配置；WoL 需 BIOS 开启及同网协助设备或已配置的 UU 路由器 |

被控通知可选程序浮窗或 Windows 通知，支持连接确认、断开及文件收发提醒。

向官方被控端拖入文件，需开启键鼠控制、剪贴板同步和文件复制。

另支持设备管理、自定义快捷键、本机诊断、性能监控、异常图标及[插件和节点图](plugins/README.md)。

远控窗口顶栏最右的按钮切换全屏。全屏观看时，操作栏默认收起；点击顶部中央短条展开，鼠标经过不会触发，移开后自动收起。触屏点顶部短条展开，点回画面收起；游戏鼠标锁定时需先释放键鼠控制（触屏不受限）。默认快捷键 Ctrl + Shift + Alt + F 可切换全屏（以自定义快捷键设置为准）。也可在「连接设置 → 本机作为主控」开启「全屏悬浮球」（默认关闭），改为点右侧悬浮球展开或收起操作栏。操作栏浮在画面上，不占画面空间。

支持本机导出及远端获取脱敏诊断包（ZIP / zstd，最多 32 MiB）；远端获取需双方 beta.3+，并开启被控端文件访问权限。

## Windows / niri 私有窗口远控拓展

两端均为 OpenUUYC 时，可在被控端由当前桌面用户显式启用私有窗口拓展：

```sh
OpenUUYC window-extension enable   # 安装/启用（不需要管理员权限）
OpenUUYC window-extension status   # 查询状态
OpenUUYC window-extension disable  # 撤销
```

主控远控窗口 → 高级设置 → **远端窗口** 可查询并激活 Windows 顶层窗口或
niri 原生窗口（`NIRI_SOCKET`）。该功能经现有已授权会话的私有 TEXT 消息交换，
不会在网络上另开服务或兼容官方 UU 客户端。**目前只提供窗口选择/聚焦，不提供
单窗口专属画面或窗口级键鼠隔离**。详细权限和验收说明：
[私有窗口拓展](extensions/window-control/README.md)。

## Windows / Linux 功能矩阵

对照本分支（v1.0.2-beta.10 加 Linux 移植）在两个平台、两种角色下的能力；功能有增减时同步更新这张表。✅ 支持，⚠️ 部分支持或有前提，❌ 不支持，— 该角色不涉及。Linux 的安装、权限与运行前提见[构建 → Linux](#linux)。

| 功能 | Windows 主控 | Windows 被控 | Linux 主控 | Linux 被控（Xorg） | Linux 被控（Wayland） |
| --- | --- | --- | --- | --- | --- |
| 登录方式 | ✅ 扫码 / 短信 | ✅ 未登录可游客协助 | ✅ 扫码 / 短信 | ✅ 未登录可游客协助 | ✅ 未登录可游客协助 |
| 同账号连接 | ✅ 可同时连多台 | ✅ 需开“允许被控” | ✅ 可同时连多台 | ✅ 需开“允许被控” | ✅ 需开“允许被控” |
| 账号权益 | ✅ 同步当前账号权益；多设备/多屏独立窗口默认放行，`OPENUUYC_ENTITLEMENTS=official` 时按权益拦 | ✅ 按主控同步的权益放行 | ✅ 同左 | ✅ 同左 | ✅ 同左 |
| 设备 ID / 验证码协助 | ✅ 含最近与收藏 | ✅ 账号及游客 | ✅ 含最近与收藏 | ✅ 账号及游客 | ✅ 账号及游客 |
| 协助邀请链接 `uuremote://` | ✅ 可选接管协议 | — | ✅ 经 .desktop 登记 | — | — |
| 画面采集 | — | ✅ DXGI 桌面复制 | — | ✅ NvFBC → MIT-SHM → 门户 | ⚠️ wlr-screencopy → 门户，需 XWayland；缩放桌面需 XWayland ≥ 23.1 |
| 硬件编码 | — | ✅ NVENC / AMF / QSV | — | ✅ NVENC / VA-API H.264 | ✅ NVENC / VA-API H.264 |
| 软件编码 | — | ✅ H.264 4:2:0 | — | ✅ H.264 4:2:0 | ✅ H.264 4:2:0 |
| 硬件解码 | ✅ DXVA H.264/H.265/AV1 | — | ⚠️ 仅 VA-API H.264 | — | — |
| 软件解码 | ✅ H.264 / AV1 | — | ⚠️ H.264；AV1 仅 8 位 4:2:0 | — | — |
| 指定显卡 / GPU 调度 | ✅ | ✅ | ⚠️ 自动（桌面所在显卡） | ⚠️ 自动，无 GPU 调度 | ⚠️ 自动，无 GPU 调度 |
| H.265 | ✅ 硬解 | ✅ 硬编 | ❌ | ⚠️ 仅 NVENC | ⚠️ 仅 NVENC |
| AV1 | ✅ 硬解 / 软解 | ✅ 硬编（视显卡） | ⚠️ 软解 8 位 4:2:0，最高 4K | ⚠️ NVENC 4:2:0，需 RTX 40 系及以上 | ⚠️ NVENC 4:2:0，需 RTX 40 系及以上 |
| 10 位 / HDR | ✅ | ✅ | ❌ | ❌ | ❌ |
| 4:4:4 真彩 | ✅ | ✅ 硬编 | ⚠️ H.264 软解，最高 4K | ⚠️ 仅 NVENC | ⚠️ 仅 NVENC |
| 键盘鼠标 | ✅ 含组合键、光标同步 | ✅ | ✅ | ✅ XTest，免设置 | ⚠️ uinput 需权限，否则仅 XWayland |
| 手柄与震动 | ❌ | ❌ | ✅ 最多四个标准手柄，连接支持手柄的官方被控端 | ❌ | ❌ |
| 绝对 / 相对鼠标 | ✅ 游戏锁定、可选节流 | ✅ | ✅ 游戏锁定、可选节流 | ✅ | ⚠️ 绝对定位需 xdg-output |
| 触摸（多点） | ⚠️ 取决于被控端：niri 被控原生多点，官方被控单指模拟 | ✅ 原生多点 | ⚠️ 取决于被控端：niri 被控原生多点，官方被控单指模拟 | ⚠️ 单指模拟 | ✅ niri 自动映射到所看屏幕（含窗口源），原生多点；可设 `OPENUUYC_NIRI_TOUCH_REMAP=0` 关闭 |
| 手写笔（压感 / 倾斜 / 橡皮擦 / 侧键） | ✅ 笔触与压感转发；被控不支持时退回触摸 | ✅ `PT_PEN` 注入 | ❌ 暂只作为鼠标/触摸 | ❌ 退回指针模拟 | ⚠️ 虚拟数位板，需 Wayland 与 `/dev/uinput` 权限；否则退回指针模拟 |
| 文字输入（移动端输入法 / 原生粘贴） | — | ✅ | — | ⚠️ 整段剪贴板粘贴，目标应用需支持粘贴快捷键；X11/XWayland 按 XFixes 光标、原生 Wayland 按 AT-SPI 聚焦输入框上报文本光标，便于控制端唤起虚拟键盘 | ⚠️ 整段剪贴板粘贴，需系统剪贴板与 uinput 权限；文本光标识别同上，待真实桌面验收 |
| 拦截本机快捷键 | ✅ | — | ⚠️ Xorg 抓键盘 / Wayland 需合成器协议 | — | — |
| 多显示器切屏 | ✅ | ✅ | ✅ 顶栏屏标签，跟随远端拓扑 | ✅ | ✅ 门户需共享多屏 |
| 播放中切换设备 | ✅ | — | ⚠️ 顶栏与全屏浮动栏，未实测 | — | — |
| 多屏独立窗口 | ✅ 标签拖出 | — | ⚠️ 标签拖出，独立窗口各一块屏；软解也可拖出，但每块屏各占一个解码器、CPU 占用随窗口数增长；Wayland 摆位由合成器决定 | — | — |
| 分辨率 / DPI 调整 | ✅ 远端设置、本地拉伸 | ✅ | ✅ 远端设置、本地拉伸 | ⚠️ RandR 分辨率（新尺寸首帧确认；30 秒未出帧回滚），无 DPI | ✅ niri 物理屏分辨率与 DPI（新尺寸首帧确认；30 秒未确认回滚）；其他合成器仍拒绝，虚拟屏按原规则 |
| 虚拟屏 / 超级屏 / 无屏兜底 | ✅ 操作远端 | ✅ 需显示驱动 | ✅ 操作远端 | ❌ | ⚠️ 仅 niri：虚拟屏与无屏兜底，内核 ≥ 6.19，需启用 openuuyc-vkms |
| 桌面声音 | ✅ 播放、调音质 | ✅ | ✅ Pulse / PipeWire / ALSA | ✅ 录监听源 | ✅ 录监听源 |
| 仅音频连接 | ✅ | ✅ | ✅ | ✅ | ✅ |
| 麦克风 / 虚拟声卡 | ✅ 发送麦克风 | ⚠️ 选装测试签名驱动 | ✅ 发送麦克风 | ❌ 无虚拟声卡 | ❌ 无虚拟声卡 |
| 剪贴板文字 / 图片 / 文件 | ✅ 含富文本 | ✅ 含富文本 | ⚠️ 无富文本，文件经 FUSE；同时连多台设备时主控剪贴板是中枢，一台设备复制的内容可在另一台粘贴 | ⚠️ 无富文本，文件经 FUSE | ⚠️ 同左，图片可能到不了 XWayland |
| 剪贴板同步开关（标题栏） | ✅ | — | ✅ | — | — |
| 文件拖放（拖入 / 拖出 / 拖回） | ✅ 三者均可 | ✅ 三者均可 | ⚠️ 拖入/拖出，无拖回 | ⚠️ 拖入/拖出，无拖回 | ⚠️ 仅拖出（需 layer-shell） |
| 向官方主控发文件（队列浮窗） | — | ✅ | — | ✅ | ❌ |
| 独立文件传输 | ✅ | ✅ 需已登录桌面 | ✅ | ✅ 根为 `\`，路径对外用反斜杠 | ✅ 同左 |
| 主控终端（对端 shell） | ⚠️ 设备详情 / 命令行，经 `cmd start` 开窗；未实测 | — | ⚠️ 设备详情 / 命令行，需终端模拟器与 `$XDG_RUNTIME_DIR`；未与真实对端联调 | — | — |
| 端口转发 | ✅ TCP / UDP | ✅ 需开许可 | ✅ TCP / UDP | ✅ 需开许可 | ✅ 需开许可 |
| 被控终端（UU 手机端的「终端」） | ❌ 不提供 | ⚠️ 需开许可，经 ConPTY；便携运行以当前用户身份（以管理员运行时就是管理员 shell），无人值守（SYSTEM）不提供；「终端会话」页只能查看、结束，本机新建与接入暂不支持；未实测 | ❌ 不提供 | ✅ 需开许可，以桌面用户身份运行；「终端会话」页可本机新建、用系统终端接上；本机开的会话另需「允许主控接入本机终端会话」才对主控可见 | ✅ 同左 |
| 批注 / 白板 | ✅ 发送 | ✅ 接收 | ❌ | ❌ 拒绝请求 | ❌ 拒绝请求 |
| 远程关机 / 重启 | ✅ | ✅ | ✅ | ✅ logind，受 polkit 约束 | ✅ logind，受 polkit 约束 |
| 远程开机（WoL） | ✅ | ✅ 含网卡配置 | ✅ | ⚠️ 网卡需手动 ethtool | ⚠️ 网卡需手动 ethtool |
| 息屏点亮与防休眠 | ✅ 观看时防休眠 | ✅ | ✅ 观看时防休眠 | ✅ DPMS 点亮 | ⚠️ 视桌面，Hyprland 等不能点亮 |
| 锁屏 / 登录界面被控 | — | ✅ 需安装服务 | — | ⚠️ GDM X11 需安装后台服务，仅画面和键鼠 | ⚠️ 登录界面须为 X11 |
| 开机自启 | ✅ 登录后进托盘 | ✅ 服务开机即可接入 | ✅ 登录后进托盘 | ⚠️ 登录桌面后才能被控 | ⚠️ 登录桌面后才能被控 |
| 托盘与被控红角标 | ✅ | ✅ | ✅ SNI，GNOME 需扩展 | ✅ | ✅ |
| 访问通知 | — | ✅ 浮窗 / 系统通知 | — | ✅ 浮窗 / 桌面通知 | ✅ 浮窗位置由合成器定 |
| 性能监控 / 异常图标 / 全屏操作栏 | ✅ | — | ✅ | — | — |
| 设备资料与壁纸 | — | ✅ | — | ⚠️ 壁纸仅部分桌面 | ⚠️ 壁纸仅部分桌面 |
| 诊断包（本机导出 / 远端获取） | ✅ 含解码检查 | ✅ | ⚠️ 无解码检查页 | ✅ | ✅ |
| 插件与节点图 | ✅ | — | ⚠️ 可管理插件，播放器无节点图 | — | — |
| 1:1 实际像素 | ✅ | — | ❌ 按钮置灰 | — | — |
| 自定义 / 全局快捷键 | ✅ | — | ⚠️ 仅播放窗口有焦点时 | — | — |
| 凭据存储 | ✅ 凭据管理器 | ✅ 装服务后由服务保管 | ✅ Secret Service，无明文回退 | ✅ 同左 | ✅ 同左 |
| 安装服务 / 驱动 | ✅ | ✅ 服务、输入与显示驱动 | ❌ 用 deb / AUR 包 | ❌ | ❌ |
| 更新 | ✅ 提醒、更新并打开、命令行 | ✅ 同左 | ⚠️ 仅提醒，查本 fork 的 Linux Release | ⚠️ 同左 | ⚠️ 同左 |
| 敏感窗口保护 | ✅ 原生兼容（被控端生效） | ✅ 零注入 GPU 遮罩、输入/剪贴板拦截与悬停提示（默认仅远程协助，可选全连接） | ✅ 原生兼容（被控端生效） | ❌ 暂仅支持 Windows 被控 | ❌ 暂仅支持 Windows 被控 |
| 隐私屏保与关闭显示屏 | ✅ 顶栏切换模式及管理云端屏保 | ✅ 隐私屏保（需后台服务 `TokenUIAccess` 及 Win10 2004+）；关闭显示屏（需虚拟显示驱动，屏蔽本机物理键鼠并保留 `Ctrl+Alt+Shift+P` 紧急退出锁屏） | ✅ 同左（自定义屏保选图需 `zenity` / `kdialog`） | ⚠️ 纯黑防窥（RandR CRTC 全零伽马 + XInput2 屏蔽本机物理键鼠 + `Ctrl+Alt+Shift+P` 退出锁屏 + 崩溃恢复看门狗）；无屏保图与关闭物理屏 | ❌ 无捕获排除遮罩与物理屏隔离 |
| 远端静音与断连自动锁屏 | ✅ 顶栏隐私面板快捷开关 | ✅ WASAPI 会话静音恢复与断连自动锁屏 | ✅ 同左 | ⚠️ 静音需 `pactl` / `wpctl`；断连锁屏经 logind | ⚠️ 同左 |

## 摄像头与体感辅助通路（实验性）

端口转发窗口提供「摄像头 TCP」和「VRChat OSC」规则草稿；点击预设不会启动采集，
保存规则、开启服务后才监听。OSC 预设默认丢弃本地等待超过 100 ms 的旧 UDP 数据，
规则流量栏显示本地丢弃数；这不是网络丢包率，也不能消除 SCTP 内的积压。

- **Linux 摄像头**：`openuuyc-camera-bridge` 将 V4L2 采集经 TCP 转发送到远端
  v4l2loopback，需手动准备虚拟设备、选择源并启动两端工具。
  [安装、命令与边界](devtools/camera-bridge.md)。不支持 Windows 虚拟摄像头或 PICO 透视相机。
- **体感姿态**：已有 OSC 输出的追踪程序可直接使用 UDP 预设；其他程序可将标准化
  JSONL 接到 `openuuyc-tracker-bridge`，输出 VRChat OSC。
  [坐标约定、时间戳与使用方式](devtools/tracker-bridge.md)。不包含硬件驱动、骨骼估计或自动校准。

以上命令随包含这些改动的新 Linux 安装包交付；旧包可从 `devtools` 用 Python 3 运行。
已验证本机合成媒体、UDP 和 WebRTC 数据通道；真实摄像头跨机器、全身体感及 VRChat
远端双眼游戏画面仍待验收，不能将辅助通路视为完整 PCVR 支持。

## USB 设备转发（Linux，实验性）

端口转发窗口的「Linux USB 设备转发」面板可将本机一个 USB 设备通过 usbip 协议
暴露给对面：被控端需 `modprobe vhci_hcd`，由对面 `usbip attach` 接管设备。
实现为内置纯 Rust 引擎，经端口转发的 TCP 规则承载 usbip 流量，无需外部命令。

- **驱动接管与恢复**：开始转发会自动解绑设备接口上的内核驱动（键盘、指纹、
  安全密钥等 HID 设备均有 usbhid 绑定），停止后自动写回 sysfs `bind` 恢复。
  恢复失败时可重新插拔设备。
- **传输支持**：控制、批量与中断传输；同步（isochronous）传输返回
  `-EOPNOTSUPP`，摄像头等依赖同步流的设备无法通过 usbip 转发。
- **生物识别与安全密钥**：指纹读卡器与 FIDO 安全密钥（passkey）作为 HID 设备
  转发。转发期间本机的触控/验证请求由对面接管，认证须在对面完成；设备列表
  会标注「安全密钥」「指纹」等类别并提示影响。
- **权限**：需要 `/dev/bus/usb/...` 节点读写权限；桌面会话通常由 udev 授予
  插拔设备，其他设备可能需要配置 udev 规则。
- **集线器**：转发根集线器会连同其下所有子设备一起被对面接管，通常应只选择
  末端设备。

## 安装与服务

主页“安装服务”会将程序安装到 `Program Files\OpenUUYC`，安装后台服务、输入和显示驱动，创建快捷方式并配置托盘自启动。安装需管理员授权及驱动证书信任；关闭主窗口进入托盘，托盘“退出”结束运行。

“连接设置 → 启动 → 开机自启”控制登录 Windows 后是否在托盘启动：安装服务后指向已安装的程序，未安装时指向当前运行的程序。后续更新保留关闭状态；若 Windows 已禁用自启动，页面会提示并提供系统启动设置入口。关闭它不影响后台服务，已授权并允许被控的常驻服务仍可在开机后接入。

安装服务并开启被控后，支持锁屏、PIN 界面及重启后未登录 Windows 时接入。

“安装服务”的确认对话框里可勾选「用 OpenUUYC 打开 UU 远程协助邀请链接」：勾上后把本用户的 `uuremote://` 协议登记给本程序，别人分享的邀请链接就会直接拉起 OpenUUYC 并填入设备 ID 和验证码。登记在安装成功后指向已安装程序，也可在连接设置中更改。只写本用户注册表，不动官方客户端的 HKLM 登记；接管前备份已有的 HKCU 登记，取消或卸载时恢复。若其他程序后来接管，则保留其设置。链接里的 `controlledLogin` 只描述被协助端当时的登录状态，不影响连接方式。

更新时运行新版 EXE，点击“更新并打开”即可更新已有安装。虚拟声卡在“连接设置 → 服务管理”中选装；卸载可选择保留虚拟显示驱动、虚拟声卡及用户数据。

### 虚拟音频驱动的使用条件

**虚拟音频驱动使用测试签名，尚未取得 Microsoft 正式签名。** 使用虚拟扬声器或接收远程麦克风，需要手动准备测试启动环境；普通画面、键鼠和桌面声音不需要此设置。

- 临时测试：Shift + 重启 → 疑难解答 → 高级选项 → 启动设置 → 重启 → **7 / F7 禁用驱动程序强制签名**，仅本次启动有效。[Windows 说明](https://support.microsoft.com/en-us/windows/experience/startup-boot/windows-startup-settings)
- 持续测试：管理员执行 `bcdedit /set testsigning on` 后重启；恢复时执行 `bcdedit /set testsigning off` 并重启。Secure Boot、BitLocker 或组织策略可能限制操作。[微软说明](https://learn.microsoft.com/en-us/windows-hardware/drivers/install/the-testsigning-boot-configuration-option)

测试启动会降低驱动加载保护，程序不会自动修改这些设置。

## 构建

### Windows

需要 Rust stable（MSVC）、Visual Studio C++ 构建工具、Windows SDK、CMake 和 NASM，命令行工具需加入 PATH。H.264 软件编解码和 AV1 软件解码使用项目 Rust 核心及 SIMD 汇编。

```powershell
git clone https://github.com/djkcyl/openuuyc.git
cd openuuyc
cargo dist
```

产物为 `target/dist/` 下的单文件 EXE。仅构建原生 EXE 可用 `cargo dist --native`；命令行参数见 `--help`。

源码已包含签名驱动包和公钥证书，构建主程序不需要签名私钥。修改驱动及发布前验证见 [驱动构建说明](drivers/README.md)。

### Linux

### PICO VR 头显（Linux 桌面模式）

支持通过本机 **OpenXR + WiVRn + WayVR** 让 PICO 头显显示并操控 OpenUUYC 的桌面窗口。WiVRn 在 Linux 和头显之间传输 VR 画面及手柄输入，WayVR 将 Wayland/X11 桌面映射到 VR 空间。OpenUUYC 的远控连接、编解码和授权机制不变，因此不会暴露额外的网络端口。

> **边界**：这是 PICO 上的原生 OpenXR 桌面映射适配（2D 浮动窗口），**不是** PICO OS 专用 OpenUUYC APK，也不是双目 3D 远程画面。手柄输入由 WayVR 映射为桌面鼠标/键盘；OpenUUYC 尚未接收原始 6DoF 追踪数据。WiVRn 官方明确列出 PICO Neo 3、PICO 4，PICO 4 Ultra 请以实际固件和 WiVRn 版本验证。

1. Linux 安装 [WiVRn](https://github.com/WiVRn/WiVRn) 和 [WayVR](https://github.com/wayvr-org/wayvr)。PICO 设备按 WiVRn 管理器指引安装与服务器相同版本的 Android VR 客户端。
2. 先执行 `OpenUUYC pico-vr doctor` 检查命令、OpenXR 运行时清单；执行 `OpenUUYC pico-vr setup` 打开配对管理器。
3. 在头显内连接 WiVRn 后执行 `OpenUUYC pico-vr launch`，使用 WayVR 的屏幕或应用视图显示 OpenUUYC 窗口并操作远端设备。若 WiVRn 已由外部进程管理，添加 `--no-dashboard`。
4. 若在头显连接前启动，WayVR 的 `--wait` 会等待 OpenXR 运行时可用。首次连接时可能需要根据 WayVR 的提示授权 PipeWire 屏幕采集。

**故障排查**：若 `doctor` 提示没有活跃 OpenXR runtime，先检查 WiVRn 客户端是否已连接；清单存在不等于已连接。WayVR 需可在 `PATH` 中找到。PICO/PC 端 WiVRn 版本必须一致。Wayland 下桌面采集依赖桌面门户与 PipeWire。WiVRn 的桌面 VR 能力不取代 OpenUUYC 自身的 UU 远控认证。


### MR 与头显（Linux）

侧边栏「头显与 MR → MR 设备」提供 PICO 原生 UU 直连说明与 PCVR 运行时偏好。
在头显上打开 OpenUUYC PICO，登录 UU 账号并选择电脑，再使用「沉浸式连接」。
桌面和应用窗口通过 UU WebRTC 视频轨传输；PCVR 双眼画面从头显的
「附加已有 VR 应用 → 附加 SteamVR 运行中场景」入口请求。
本页已移除 ADB/scrcpy 投屏入口，不要求为原生串流开启 USB 调试。
沉浸式会话的屏幕支持自动/并排/环绕工作区、近/标准/远观看距离与一键重定位，
布局会记住；详见 [PICO 空间工作区](pico-android/docs/XR-WORKSPACE.md)。
真实游戏、头显双眼画面与交互仍需实机联测。


### 查看 Android 手机共享屏幕

在「我的设备」或手机设备详情中点击「查看屏幕」。手机需运行支持共享的新版 UU，
保持在线、开启「允许本机共享屏幕」，并在收到请求后同意连接及 Android 系统录屏授权。
桌面端先发送官方 `android_control_request`，仅在收到目标手机明确同意后加入观看房间。
拒绝、开关未开启、手机 UU 未在前台、正在共享或处理其他请求时会给出原因。
手机共享采用只读观看；不会开放鼠标、键盘或手柄控制，也不允许强制接管。

手机同意后通过 `android_control_result` 推送回执，服务端只把该推送投递到**本机自己的
在线房间**。一台设备同一时间只能占有一个在线房间：另建房间会让服务端释放原房间
（信令 2005「signaling room was released」），本机随即离线，手机的回执无处投递，
手机侧只显示「RPC传输不支持」，桌面端则一直等到超时。因此图形界面已经持有在线房间时，
共享请求直接复用该房间的推送通道，不再调用 `/api/v1/room/create`；只有没有在线房间的
CLI 进程才自建一次性账号房间。若等待期间在线房间被释放，共享会立即报错而不是空等 60 秒。

### 窗口级取流（waypipe 风格）

Linux 被控支持把**单个应用窗口**作为一块"屏幕"取流：主控切屏菜单和
PICO 沉浸式屏幕子菜单里，应用窗口与显示器并列出现，选中后走同一条按屏视频轨管线。
PICO 端窗口按视频轨的真实宽高自适应比例，应用窗口缩放后下一帧即跟随；鼠标与触摸
坐标按窗口当前在桌面上的实时位置换算注入，窗口移动无需等目录刷新。

实现按会话类型分两条路：

- **Xorg（X11）**：XComposite 的 NameWindowPixmap 读窗口自己的缓冲，**不含窗口
  管理器装饰，也不含遮挡在它上面的其他窗口**，窗口被完全遮挡时照常出图——这正是
  waypipe 的按窗口转发语义。会话里没有合成器时，采集自己以 Automatic 方式重定向
  目标窗口，Drop 时撤销。
- **Wayland（niri 等）**：`ext_foreign_toplevel_list_v1` 枚举顶层窗口，
  `ext_image_copy_capture_v1` 的顶层源按窗口取帧，合成器有 damage 才推帧；
  niri 会话上窗口位置经 `niri msg` 的 IPC 解析到输出原点 + 工作区视图位置，
  输入注入按该逻辑矩形换算。其他合成器若实现了同一套 staging 协议也能枚举
  （输入定位目前只接了 niri 的 IPC）。

窗口源的 **帧率按窗口所在屏幕报**：目录里的 `fps` 取窗口中心落在的那块输出的刷新率
（X11 走 RandR 输出矩形，niri 走合成器布局），144 Hz 屏上的窗口就是 144；
套不进任何输出时才退回 60。

窗口源不是显示器，没有自己的 `Target`，显示设置菜单里原本只能选窗口当前尺寸。
被控端改为上报**它所在屏幕支持的分辨率**（与显示器同一份预设清单），
上限是该屏幕边长 ×4；超过上限的档位不出现，不会静默缩成别的尺寸。

主控「高级设置 → 远端窗口」里每个窗口带一个「尺寸」菜单，选项就是被控端上报的
这份分辨率清单（外加窗口当前尺寸）。选中后经同一私有拓展请求窗口管理器改窗口
大小：X11 先发 EWMH `_NET_MOVERESIZE_WINDOW`，不认这条消息或只按窗口框算尺寸的
窗口管理器再退回只改客户区的 `ConfigureWindow`；niri 走 IPC 的
`SetWindowWidth`/`SetWindowHeight`，按窗口所在输出的缩放把物理像素换算成逻辑
像素。窗口管理器与客户端仍可拒绝（最小尺寸、全屏、网格约束），拒绝作为错误回执
显示，列表保留原条目；成功回执带回被控端重新枚举后的实际尺寸，主控随即请求一次
屏幕目录刷新，窗口源的当前分辨率跟着变，不必等被控端 1 秒定时刷新。

反过来也成立：被控端本机拖动窗口边缘、应用自己换分辨率或切全屏时，窗口源在
下一次目录刷新（1 秒内）按新尺寸重建采集与编码参数，主控画面跟着变，不必重连；
新建窗口或窗口消失仍按「源已消失」的既有路径处理。

清单最多 16 个可见窗口（输入几何总量上限 32 块屏）。Linux 主控切屏标签右侧有
「刷新远端屏幕/窗口列表」按钮：窗口源以模拟屏上报，点击会让被控端立即重新枚举一次
（新开/关闭的窗口、改过的标题和尺寸），不必等被控端 1 秒定时刷新；Android/PICO 的
屏幕选择也支持超出单页的列表：手机端弹窗可上下滚动，XR 下拉按当前屏所在页打开并
显示页码，摇杆仍可翻页。

被控端「连接设置 → 被控设置」的「最小窗口尺寸」可以调整窗口源的宽、高下限
（默认 32 × 32 px，范围 0–8192，0 表示该边不限制）。宽或高不足的窗口不会作为
屏幕源上报，通知气泡、提示框、小工具面板等悬浮窗因此不会进入主控的屏幕/窗口
列表，也不会占用 16 个窗口名额；上限在 X11 与 Wayland（niri）两条窗口枚举路径上
同时生效。设置修改后在下一次 1 秒目录刷新生效，主控点「刷新远端屏幕/窗口列表」
可立即生效；已在观看的窗口缩到下限以下时按「源已消失」的既有路径停止该路视频。
同一区域的「窗口级上报」开关（默认开启）可完全关闭应用窗口源上报：关闭后
被控端跳过窗口枚举，主控的屏幕/窗口列表里只保留显示器，正在观看的窗口源按
「源已消失」停止，重新开启后随目录刷新恢复。
同一区域的「排除悬浮窗」开关（默认开启）让悬浮窗不再作为窗口源上报：X11 按
EWMH 的悬浮窗类型（对话框、工具面板、菜单、提示框、通知等）、置顶/模态/跳过
任务栏状态以及 `WM_TRANSIENT_FOR` 识别；Wayland 在 niri 会话上按 IPC 的
`is_floating` 识别。没有浮动状态接口的其他 Wayland 合成器只按「最小窗口尺寸」
过滤。关闭该开关后，这些窗口按普通窗口源上报。

被控端「连接设置 → 被控设置」另有「窗口独立设备」开关（默认关闭，Linux 显示）：开启后，
应用窗口源在屏幕目录里携带 OpenUUYC 私有字段 `PbScreen.openuuyc_device`
（设备名「应用窗口」，kind=1），OpenUUYC 主控把窗口源显示为
「应用窗口 · 窗口标题」，拖出的独立窗口标题也使用该名称，与显示器设备分开；
关闭时行为与旧版一致。官方 UU 主控忽略这个私有字段，仍把窗口当作普通模拟屏，
不影响官方互通。该字段只影响展示与分组，不改变 screen id、视频轨或输入注入。

**边界**：窗口最小化或关闭按"源已消失"的既有恢复路径结束该路视频；Wayland 的
窗口缓冲是预乘 ARGB，半透明区域不反预乘；依赖真实显示目标的操作（DPI、把窗口
换成超级屏）对窗口源明确报错，不会静默失败；窗口尺寸只能经窗口管理器请求，
全屏/最大化或固定尺寸的窗口会拒绝。

### 输入框识别与虚拟键盘

控制端（PICO 智能输入法、手机端虚拟键盘）依据被控端上报的
`cursorType == 32513`（I-beam）与 `cursorScreen` 判断远端是否有输入框。
Linux 被控端：

- **X11 / XWayland**：XFixes 读取实际光标名并映射到系统光标类型；窗口源移动或
  缩放后，光标上报改用采集循环的实时几何，不再等 1 秒目录刷新。
- **原生 Wayland 应用**：XFixes 看不到合成器光标，改用 AT-SPI 无障碍总线观察
  当前聚焦的输入框（角色、状态与屏幕矩形）。在 Wayland 会话里，只要被观看的
  屏幕上有聚焦输入框，就按文本光标上报，不依赖可能滞留的 XWayland 指针位置。
  `OPENUUYC_ATSPI=0` 可关闭；没有无障碍总线时静默退回 XFixes。该通路只读事件，
  不读取文字，也不记录事件内容。
- **合成器原生通道**：Wayland 没有给第三方应用观测他人文本焦点的协议
  （`zwp_text_input_v3` 只覆盖自己的 surface，`zwp_input_method_v2` 与用户的输入法
  互斥），所以合成器只提供它本来就公开的焦点信息，AT-SPI 仍是角色判据：
  niri 走 `NIRI_SOCKET`、Hyprland 走 `hyprctl -j activewindow`，给出聚焦窗口的全局
  矩形，用来把 AT-SPI 的窗口相对坐标换算成屏幕坐标，并丢弃不属于聚焦窗口的
  迟到焦点事件；KWin（Plasma）的 D-Bus `org.kde.kwin.VirtualKeyboard` 直接用
  `active` + `activeClientSupportsTextInput` 回答「当前是否有文本输入焦点」，
  无障碍总线拿不到矩形时按聚焦窗口上报。这些通道全部只读，缺一个就少一层信息，
  不影响其余路径。

限制：应用需要开启无障碍支持（GTK/Qt 通常由桌面无障碍开关控制）；AT-SPI 屏幕
坐标与指针坐标在分数缩放、多屏混合缩放时可能不一致；只读文档或未暴露
`EDITABLE` 状态的控件按非输入框处理。真实 GTK/Qt 应用仍待桌面验收。

### SteamVR PCVR 双目镜像

SteamVR 场景镜像按每眼原生纹理尺寸采集，最大支持 **4096×4096/眼**；不支持的尺寸会明确拒绝，不再静默缩小。渲染眼位/FOV 与对应帧一起传输，并在投射前完成外部坐标系配准。

这是分辨率与投影几何的 1:1 路径，不是逐像素无损传输：当前视频仍为 H.264 8-bit 4:2:0 编码。真实 SteamVR 验收需要正在运行的 SteamVR 场景和头显；合成夹具不构成实机证据。

视频码率不再固定为 20 Mbps，而是在 **2–20 Mbps** 之间自适应：

- Linux 发送端每次发包前读取视频通道（无序 SCTP）的 `bufferedAmount` 队列。高于 128 KiB 时每 100 ms 最多下调一次到原来的 3/4，直到 2 Mbps 下限；发送超时同样视为拥塞。队列连续采样保持不高于 32 KiB 达 2 s 才逐级回升（每次 10%，至少 250 kbps），回升不会超过 20 Mbps 上限。中间的队列区间不做调整，避免抖动。
- 新码率直接作用于已初始化的软件 H.264 编码器，整个会话只创建一次编码器，既不重建也不重新协商解码器。
- 头显状态栏显示当前目标码率（如 `自适应码率 12.5 Mbps`），发送帧率仍按原有 1 s 窗口统计。

眼动注视点编码是**默认关闭**的可选项：

- OpenXR 会话启动时只查询扩展声明与系统能力，用于显示支持状态；**只有用户在头显菜单显式同意后**，并且运行时与远端都支持时，应用才会定位、读取并发送实时注视姿态。绑定动作不代表读取或发送眼动数据。
- 运行时未声明该扩展或未报告眼动支持时，不会创建注视动作；界面显示「OpenXR 运行时未报告眼动支持」，追踪包保持 V2（400 字节）格式，行为与之前完全一致。
- 远端确认支持后，头显把每帧的注视姿态（LOCAL 空间位置 + 朝向）和 `XrEyeGazeSampleTimeEXT` 采样时间附在追踪包末尾（OUVR V3，444 字节）；样本缺失时发空样本，不会伪造原点或默认注视。
- Linux 端要求样本时间与本帧 `xr_time` 相差不超过 100 ms，并只使用最近 50 ms 收到的样本；缺失、失效或过期样本一律回退为均匀 QP 映射，不会误把边缘当中心。
- 注视点射线按每眼真实 view/FOV 投影到 SBS 画面，中心区宏块 QP 偏移 −4，外围（约 0.38 rad 外）偏移 +8，中间按视线夹角线性过渡；QP 表每帧复用、不重新分配。
- V3 只在远端声明 `gaze_version ≥ 3` 时发送，否则降级为 V2；V2 只在 `tracking_version ≥ 2` 时发送，否则降级为 V1。镜像后端和旧版 SteamVR 桥只收到 V1/V2，不会看到未知的注视点尾部。

需要 Rust stable（edition 2024）与 C/C++ 工具链。

#### Arch / Omarchy

[`packaging/aur/`](packaging/aur/README.md) 里有两份 AUR 配方：`openuuyc-bin` 安装 Release 里的压缩包，`openuuyc-git` 跟踪 `linux-port` 分支源码构建。它们还没有发布到 AUR，可以直接在本地构建：

```bash
cd packaging/aur/openuuyc-bin && makepkg -si
```

Omarchy 用户可以把 [`packaging/omarchy/omarchy-menu.jsonc`](packaging/omarchy/omarchy-menu.jsonc) 里的条目加进 `~/.config/omarchy/extensions/omarchy-menu.jsonc`，从 `Super + Space → Install → Service` 安装。不用 AUR 时，在源码目录构建后（或解压 Release 里的 `OpenUUYC-<版本>-x86_64-linux.tar.zst` 后）运行 `./install-omarchy.sh`，它会安装程序、桌面入口、uinput 规则和 Omarchy 菜单项（`--uninstall` 卸载）。

自建：

```bash
sudo pacman -S --needed base-devel cmake clang nasm pkg-config rust \
    libva libx11 libxcb libxrandr libxi libxcursor libxfixes \
    libxkbcommon libxkbcommon-x11 wayland libglvnd vulkan-icd-loader \
    dbus alsa-lib openssl fuse3 noto-fonts-cjk
cargo build --release --bin OpenUUYC
```

#### Debian / Ubuntu

Ubuntu 22.04 及以上：

```bash
sudo apt install build-essential cmake clang nasm pkg-config libva-dev \
    libasound2-dev libdbus-1-dev libxkbcommon-dev libxkbcommon-x11-dev \
    libwayland-dev libx11-dev libxcb1-dev libxrandr-dev libxi-dev libxcursor-dev \
    libgl1-mesa-dev libvulkan-dev libudev-dev libssl-dev fonts-noto-cjk fuse3
git clone https://github.com/djkcyl/openuuyc.git
cd openuuyc
cargo build --release
./target/release/OpenUUYC gui
```

#### 被控端虚拟显示器（可选）

主控可以要求被控端凭空多出一块显示器。写内核的 configfs 只有 root 能做，所以包里另带一个小程序 `openuuyc-vkms` 和一份套接字激活的系统服务：平时不跑，第一次用到时由套接字拉起。条件：

- **Linux 6.19 或更新的内核**，且编译了 `CONFIG_DRM_VKMS`。更老的内核上 VKMS 没有 configfs 接口（`modinfo -F parm vkms` 里没有 `create_default_dev` 就是），程序不会去碰它，诊断页会写「内核不支持」；
- systemd（套接字激活）；
- 当前合成器能把新输出接进桌面布局，**目前只有 niri**。其他桌面（GNOME、KDE、sway、Xorg……）上主控不会出现「添加虚拟屏」这个入口。

**无屏兜底**：被控机一块启用的输出都没有时（显示器没接或没启用），连接时会自动接一块兜底屏，条件同上（niri、内核 ≥ 6.19、已启用 `openuuyc-vkms.socket`）；不满足时照旧连不上，并报「本机没有可用的显示器，也无法自动添加兜底屏」和具体原因。兜底屏断线保留：有连接在时，别的屏接入并出帧后由连接回收；没有连接时，别的屏启用满 2 秒就收掉。进程退出时随辅助程序收回，退出过程中不会再新建。它和主控添加的虚拟屏一样占用辅助程序给每个用户的 4 条连接中的 1 条。

deb 与 AUR 包都会装上它，但**不会替你启用**：不启用一切照旧，只是诊断页里「虚拟显示器」那一行显示「已安装，服务未启用」。启用：

```bash
sudo systemctl enable --now openuuyc-vkms.socket
```

从源码构建或手动安装时，把 `crates/vkms` 编出来的 `openuuyc-vkms` 装到 `/usr/bin/`、两份单元装到 `/usr/lib/systemd/system/`，再执行上面那条命令：

```bash
(cd crates/vkms && CARGO_TARGET_DIR=../../target cargo build --release --locked)
sudo install -Dm755 target/release/openuuyc-vkms /usr/bin/openuuyc-vkms
sudo install -Dm644 packaging/linux/openuuyc-vkms.socket \
    packaging/linux/openuuyc-vkms.service /usr/lib/systemd/system/
sudo systemctl daemon-reload && sudo systemctl enable --now openuuyc-vkms.socket
```

#### 被控端输入权限（Wayland 必需）

Wayland 会话下键鼠经 `/dev/uinput` 注入。安装包会带上 udev 规则，重载后当前登录用户即可使用：

```bash
sudo udevadm control --reload-rules && sudo modprobe uinput
echo uinput | sudo tee /etc/modules-load.d/uinput.conf
```

规则使用 `TAG+="uaccess"`，由 systemd-logind 给本机活动会话授权，**不需要把用户加进 `input` 组，也不需要重新登录**。从源码构建或手动安装时，把
[`packaging/linux/60-openuuyc-uinput.rules`](packaging/linux/60-openuuyc-uinput.rules)
放到 `/etc/udev/rules.d/` 即可。没有权限时程序会记录一条警告并回退到 XTest（只影响 XWayland 客户端）。Xorg 会话不使用 uinput，无需这一步。

Wayland 下被控先用合成器自己的 wlroots screencopy（Sway、Hyprland、niri 等都提供），不需要门户，也不弹授权。合成器不提供或无法复制画面时（GNOME、KDE 等）改用 XDG 屏幕共享门户：

```bash
# GNOME / KDE
sudo pacman -S --needed xdg-desktop-portal-gnome   # KDE 为 xdg-desktop-portal-kde
# wlroots 系合成器也走门户时（如 OPENUUYC_CAPTURE=portal）：Hyprland 为 xdg-desktop-portal-hyprland，Sway 等为 xdg-desktop-portal-wlr
```

经门户采集时，首次被控会弹出一次共享授权，之后记在 `~/.local/share/OpenUUYC/screencast-restore-token`。

KDE 的授权对话框除各块显示器外还会列出「共享完整工作区」「共享区域」「共享虚拟屏」；
OpenUUYC 按显示器采集，请直接勾选要共享的显示器（可多选）。只授权工作区或区域时，
画面尺寸与所选显示器对不上的会被明确报错拒绝，不会把整张桌面错当成某一块屏。

如果 KDE 上日志或诊断报 `Portal request didn't succeed with no information`，
多半是 `~/.config/xdg-desktop-portal/portals.conf` 里的通用 `[preferred]`
（例如以前为 niri/GNOME 写的 `default = gnome;gtk`）盖过了系统的
`kde-portals.conf`，把 ScreenCast 分给了没有该接口的 GNOME 后端。给 KDE 单独写一份
`~/.config/xdg-desktop-portal/kde-portals.conf` 再重启 `xdg-desktop-portal.service`：

```ini
[preferred]
default=kde
org.freedesktop.impl.portal.Settings=kde;gtk;
org.freedesktop.impl.portal.Secret=kwallet
org.freedesktop.impl.portal.Notification=plasmanotify
```

#### 硬件解码 / 编码

- **解码**：H.264 走 VA-API。AMD 用 `mesa`，Intel 用 `intel-media-driver`，NVIDIA 用 `libva-nvidia-driver`（Ubuntu 为 `nvidia-vaapi-driver`；并设 `NVD_BACKEND=direct`）；libva 2.15 以前认不出 NVIDIA 显卡对应的驱动，程序会自行指定，无需设置 `LIBVA_DRIVER_NAME`。
- **编码**（被控）：Linux 已支持 NVIDIA NVENC（H.264 / H.265；AV1 需 RTX 40 系及以上），运行时直接加载 NVIDIA 驱动的 CUDA/NVENC 库，不需要 CUDA Toolkit。确保 NVIDIA 驱动正常（`nvidia-smi` 可用），混合显卡机器 NVENC 使用桌面所在的 NVIDIA GPU；AMD 与 Intel 经 VA-API 编码 H.264（Intel 需 `intel-media-driver` 或 `libva-intel-driver`，AMD 用 `mesa`），都不可用时回退软件编码。NVIDIA 解码目前依赖 VA-API 转接驱动 `libva-nvidia-driver`（Ubuntu 为 `nvidia-vaapi-driver`，设 `NVD_BACKEND=direct`）。
- **老 Intel GPU / 虚拟机**：Haswell/Broadwell 的 Vulkan 驱动未通过一致性认证，程序仍会使用它（设 `WGPU_ALLOW_UNDERLYING_NONCOMPLIANT_ADAPTER=0` 恢复 wgpu 默认的隐藏行为）；驱动无法向 Wayland surface 呈现时，可安装 `vulkan-swrast`（lavapipe）并用 `OPENUUYC_BACKEND=gl` 或 `OPENUUYC_BACKEND=vulkan` 指定界面后端。
- **GPU 设备选择 / 丢失**：Linux UI 默认优先低功耗适配器，在混合显卡机器上通常是集显，以免 UI 占用独显显存；`WGPU_POWER_PREF=high` 可请求高性能适配器。集显不可用或不支持当前窗口时仍会回退到独显。设备丢失时程序会记录 wgpu 报告的原因并退出；失效设备不能原地恢复，重启后会重新创建设备。若问题只出现在 Vulkan，可尝试 `OPENUUYC_BACKEND=gl`；Haswell/Broadwell 也可设 `WGPU_ALLOW_UNDERLYING_NONCOMPLIANT_ADAPTER=0` 避开未认证适配器。

#### 运行前提与开关

- **运行环境**：登录态存在系统密钥环（Secret Service，需要 gnome-keyring、KWallet 等，没有明文回退）。托盘用 StatusNotifierItem，GNOME 需要 AppIndicator 扩展（Ubuntu 默认启用），桌面没有托盘时关闭窗口即退出；面板比程序晚起来时每 2 秒重试，托盘一出现就改回关闭收进托盘。粘贴远端文件要 `fuse3`。Wayland 会话被控也要有 XWayland（显示器列表与输入注入器都先连 X 服务器）；缩放（含分数缩放）的桌面上，门户共享的屏幕按合成器 `xdg-output` 布局里的输出名与所选显示器配对，需要 XWayland 23.1 及以上（输出以连接器命名）且程序能拿到 `WAYLAND_DISPLAY`，配不上时报错，不会采错屏。拖出文件的预览图要 `gio` 与 `rsvg-convert`。
- **开机自启**：桌面接进 `graphical-session.target` 时是 systemd 用户单元 `app-openuuyc.service`（`journalctl --user -u app-openuuyc` 看日志）。单元名与 `openuuyc.desktop` 对应，门户才认得出这是 OpenUUYC，KDE 记下的屏幕共享授权才能沿用；旧版本启用的 `openuuyc.service` 在程序启动时迁移过去，迁移前的那次登录由它转发。否则写 `~/.config/autostart/openuuyc.desktop`。两者都不处理的合成器（无 uwsm 的 sway、Hyprland 等）请自行启动 `OpenUUYC gui --background`。再次启动程序会经 `$XDG_RUNTIME_DIR/openuuyc/control.sock` 唤起已运行的控制中心。
- **窗口大小**：控制中心是自绘标题栏的无边框窗口，拖动窗口边缘或四个角即可改变大小（边框 6px 内是抓手），实际落位由窗口管理器负责。最小 940×664（含 44px 标题栏），1280×800 的笔记本、平铺合成器分出的一列，或临时挪到一边都够用；页面按可用宽度重排（设备行在 760 以下折成两行，各页自带滚动条）。关窗或收进托盘前的大小记在 ~/.local/share/OpenUUYC/window-size.json，下次按它打开，换到更小的屏幕会夹到屏幕内。Wayland 平铺合成器默认把窗口排成一列、边缘拖动归合成器管，此时给窗口一条浮动规则就能恢复普通窗口的拖拽：niri 用 window-rule { match app-id="openuuyc"; open-floating true; }，sway 用 for_window [app_id="openuuyc"] floating enable，Hyprland 用 windowrulev2 = float,class:^(openuuyc)$。窗口的 app-id 是 openuuyc。
- **协助邀请链接**：安装包的 `openuuyc.desktop` 登记了 `x-scheme-handler/uuremote`，没有 Windows 那样的接管开关，可用 `xdg-mime default <程序>.desktop x-scheme-handler/uuremote` 改。便携运行时把链接作为唯一参数传给程序。
- **被控终端**：默认关闭，在被控设置的访问权限里打开，打开时会确认一次；以 root 运行时不提供，本机也不能新建。shell 跑在 pty 上，断线后保留、重连可接回（重开同一会话即接管，旧连接不再收输出），接回时重画当前屏幕，不带回已滚出屏幕的输出；主控开的会话在退出或切换账号、关闭终端开关、禁止被控或在本机断开连接时结束，两端都没有附着 30 分钟后也会结束。设置页显示运行中的会话数，可一键结束全部。
  - **终端会话页**：侧边栏常驻，列出全部会话，可结束；也能在本机新建会话，或用系统终端接上任一会话（`$TERMINAL` 优先，再找常见的终端模拟器）。命令行是 `OpenUUYC terminal [编号或名字]`、`--list`、`--new [名字]`，控制中心没在跑时新建和接入会以 `gui --background` 把它拉起来。本机经 `$XDG_RUNTIME_DIR/openuuyc/terminal.sock` 接入，只有同一用户能连。本机与主控同时附着时输入输出同步，终端按两边较小的尺寸显示；关掉本地终端只断开这一端。本机开的会话不会因空闲被结束，shell 退出后从列表消失。
  - **本机会话对主控的可见性**：本机开的会话默认不对主控可见，主控看不到、也接不上。要让主控接入，在「终端」下再打开「允许主控接入本机终端会话」，打开时会再确认一次，关闭终端开关时它一并关闭。主控接入本机会话时访问通知会写明；关掉这一项后主控立即断开这些会话，shell 留给本机。
- **主控终端**：设备详情的「终端」按钮对每台对端开一条专用终端连接，列表和所有本机终端窗口共用它；该设备的观看窗口开着时按钮不可用，对端正被占用时面板只报错、可重试，不能在这里确认接管。终端窗口用系统终端模拟器打开（`$TERMINAL` 优先，再找 `xdg-terminal-exec`、foot、alacritty、kitty、konsole、ghostty、wezterm、gnome-terminal、xterm），窗口里的 `OpenUUYC terminal` 经 `$XDG_RUNTIME_DIR/openuuyc/terminal-controller.json` 里的本机端口和令牌接到控制中心；没有 `XDG_RUNTIME_DIR` 时不开这个通道，只能在控制中心没运行时用命令行直连。面板关着时不轮询列表，没有窗口、面板也关了 10 秒后断开。
- **远程开机**：配置网卡需要 root，程序内不提供，请用 `sudo ethtool -s <网卡> wol g`。远程关机与重启经 systemd-logind，受 polkit 约束。
- **更新**：「关于」页检查本 fork 的 Release，按基础版本再按 `linux.N` 构建号比较，有新版时打开发布页，由你下载 deb / AUR 包更新，不自动安装。发版构建的「关于」页显示完整 tag（如 `1.0.2-beta.5-linux.11`）；自己编译或 `openuuyc-git` 没有构建号，同一基础版本的任何发布都会提示更新。下面的「命令行更新」只适用于 Windows。
- **Gamescope**：在 SteamOS 游戏模式中，将原生程序添加为非 Steam 游戏即可，无需指定兼容性工具。启动时处理显示连接与缩放，控制中心匹配当前屏幕尺寸；保留手动设置的缩放比例。登录凭据使用系统配置的 Secret Service，锁定时先请求解锁；KWallet 解锁窗口会关联到当前 Steam 应用。
- **手柄**：Linux 主控通过系统 SDL2 2.0.6 及以上读取标准手柄（Arch 安装 `sdl2-compat`，Debian / Ubuntu 安装 `libsdl2-2.0-0`），支持双摇杆、十字键、按钮和双扳机，震动回传还需要 SDL2 2.0.9 及以上版本和兼容手柄。SteamDeck 的 Steam Input 选择手柄布局（例如「支持视角控制的手柄」）。开启远控输入、将焦点留在播放窗口并松开已有按键后开始转发；失焦、操作本地菜单、拔出或断开连接时释放远端状态并停止震动。
- **环境变量**：`OPENUUYC_CAPTURE` 指定采集后端顺序（如 `nvfbc`、`niri`、`wlr`、`x11,portal`；Niri 桌面默认优先走其原生 `org.gnome.Mutter.ScreenCast` + PipeWire 推流，打不开时自动回退 wlr-screencopy）；VA-API 解码默认尝试通过 DMA-BUF 直接交给渲染器；不支持导入或导出失败时自动回退 CPU 回读，`OPENUUYC_ZEROCOPY=0` 可强制关闭（驱动接受导入但画面异常时也可使用）；门户采集默认请求 DMA-BUF 缓冲并在 GPU 上完成缩放与格式转换（零拷贝），合成器或驱动不支持时自动退回共享内存与 CPU 回读，`OPENUUYC_CAPTURE_DMABUF=0`、`OPENUUYC_GPU_CONVERT=0` 可分别强制关闭；`OPENUUYC_BACKEND=gl|vulkan` 指定界面后端；`WGPU_POWER_PREF=low|high|none` 控制适配器选择偏好（默认 `low`）；同时连接多台设备与多屏独立窗口默认放行、交给服务端裁决（免费账号通常没有 `multi_channel`/`multi_window` 权益），`OPENUUYC_ENTITLEMENTS=official` 恢复官方客户端按这两份权益抢先拒绝的行为。

`cargo dist` 只用于 Windows 打包，Linux 直接用 `cargo build`。

[`devtools/probes/`](devtools/probes/README.md) 里是验证 Linux 零拷贝与 GPU 颜色转换可行性的开发用探测程序（C 与一个独立的 Rust 小工程），不参与构建，用于在新驱动或新显卡上先确认 dmabuf 导出、Vulkan 导入和 VA-API 编码是否可用。

Arch / EndeavourOS 的构建依赖：

```bash
sudo pacman -S --needed base-devel rust nasm clang pkgconf libva alsa-lib dbus \
    libxkbcommon libxkbcommon-x11 wayland libx11 libxcb libxrandr libxi \
    libxcursor libglvnd vulkan-icd-loader openssl fuse3 noto-fonts-cjk
```

打包为 deb（GitHub Actions 的 “Linux deb” 工作流在 Ubuntu 22.04 上分别为 amd64 与 arm64 原生构建同样的包，产物见运行页面的 Artifacts，打 `v*` 标签时附到 Release，Release 说明末尾的「下载地址」按附上的文件自动生成。arm64 包只做了编译与安装检查，没有在 ARM 机器上实际运行过；Release 里的压缩包与单文件程序只有 x86_64）：

```bash
cargo install cargo-deb
cargo build --release --bin OpenUUYC
cargo deb --no-build
sudo apt install ./target/debian/openuuyc_*.deb
```

安装后从应用菜单启动，或运行 `OpenUUYC`。

便携构建也可以安装到当前用户，不需要 root：`OpenUUYC install`（或图形界面「关于 → 安装到系统」）会把程序复制到 `~/.local/bin/OpenUUYC`，写入桌面入口和图标，并登记 `uuremote://` 链接；`OpenUUYC install --uninstall` 只移除这些文件，账号与设置保留。

## 命令行更新

从新下载的程序包运行 `OpenUUYC.exe update --silent`，静默更新已有安装。会中断当前连接，完成后不自动打开控制中心或重启 Windows；非管理员运行时仍需确认系统 UAC。

无人值守脚本使用 `update --silent --no-elevate`，由安装所属用户的管理员终端执行；权限不足返回 740，不弹 UAC。退出码：0 成功、3010 需重启、170 已有安装操作、1605 未安装、2404 驱动占用，其他失败为 1。不要同时保留其他更新窗口。

## 反馈与许可

问题和建议请提交到 [Issues](https://github.com/djkcyl/openuuyc/issues)。报告问题时附上双方版本、操作步骤、大致发生时间及导出的诊断包，分享前检查是否含私人信息。

- **运行环境**：登录态存系统密钥环（Secret Service，无明文回退）；托盘使用 StatusNotifierItem（GNOME 需 AppIndicator 扩展，无托盘时关窗即退出）；粘贴远端文件需 `fuse3`，拖出预览图需 `gio` 与 `rsvg-convert`；Wayland 被控需 XWayland（缩放桌面需 XWayland ≥ 23.1 且具备 `WAYLAND_DISPLAY`）。
- **开机自启**：桌面接入 `graphical-session.target` 时使用 systemd 用户单元 `app-openuuyc.service`（日志见 `journalctl --user -u app-openuuyc`），否则写 `~/.config/autostart/openuuyc.desktop`；无管理的合成器请自行启动 `OpenUUYC gui --background`。
- **登录界面被控**：在「设置 → 启动」经 pkexec 安装后台服务 `openuuyc-host.service`（仅支持 deb / AUR 包与 GDM 的 X11 登录界面；若为 Wayland 需在 `/etc/gdm3/custom.conf` 或 `/etc/gdm/custom.conf` 的 `[daemon]` 设 `WaylandEnable=false` 并重启）。服务以非 root 的 `openuuyc` 用户运行，登录界面仅开放画面与键鼠（没有桌面声音），日志见 `journalctl -u openuuyc-host`。登录后连接要交给桌面里的控制中心，原连接会断开：被控端先发出「系统会话变化」通知，OpenUUYC 主控会等设备重新上线（约 10 秒）后自动重连，官方主控需手动重连。
- **远程终端（主控 / 被控）**：
  - 主控端使用与 Windows 相同的内置多标签页终端模拟器（`alacritty_terminal`），可从设备详情页直接打开，支持 512 KiB 历史回滚、多 Shell 自动发现与 SGR/X10 鼠标透传。
  - 被控端在桌面用户进程内经 POSIX pty 运行（默认开启、可在访问权限中关闭，root 与登录界面服务不可用），暂不支持 Windows 的独立守护进程（更新不断连）与锁屏密码远程解锁。
- **休眠、电源与隐私控制**：经 systemd-logind 监听休眠，恢复后自动作废跨休眠会话；界面跑在 NVIDIA 显卡上时，控制中心唤醒后自动重启一次（NVIDIA 驱动睡眠后会让原进程的绘制变得极慢，表现为只剩一两帧），原来开着的窗口会重新打开；远程关机/重启受 polkit 约束；WoL 需手动执行 `sudo ethtool -s <网卡> wol g`；被控端远端静音依赖 `pactl` 或 `wpctl`，断连自动锁屏经 `systemd-logind` 触发；Xorg 被控端「隐私屏保」通过 RandR CRTC 全零伽马实现纯黑防窥、经 XInput2 仅抓取物理键鼠（不影响 XTest 远控注入），并以独立看门狗进程 `OpenUUYC privacy-recovery` 保证崩溃后自动还原屏幕，按本机 `Ctrl+Alt+Shift+P` 可随时退出并锁屏；主控端隐私面板上传自定义屏保图片需系统安装 `zenity` 或 `kdialog`。
- **邀请链接与更新**：安装包通过 `openuuyc.desktop` 注册 `uuremote://`（可用 `xdg-mime default` 更改）；「关于」页检查本 fork Release，仅提醒并打开发布页，不自动安装。
- **Gamescope 与手柄**：SteamOS 游戏模式将原生程序添加为非 Steam 游戏即可，无需兼容层；Linux 主控通过系统 SDL2（`sdl2-compat` / `libsdl2-2.0-0`，≥ 2.0.6，震动 ≥ 2.0.9）转发标准手柄，焦点位于播放窗口并开启远控输入后生效。
- **环境变量与探测**：`OPENUUYC_CAPTURE` 指定采集顺序（如 `nvfbc`、`wlr`、`x11,portal`）；`OPENUUYC_BACKEND=gl|vulkan` 指定界面后端；`OPENUUYC_ZEROCOPY=1` 开启 VA-API dmabuf 零拷贝（仅 Intel 验证）；`OPENUUYC_CAPTURE_DMABUF=1` 与 `OPENUUYC_GPU_CONVERT=1` 为门户采集实验开关。零拷贝与 GPU 转换探测工具见 [`devtools/probes/`](devtools/probes/README.md)。

## 反馈与许可

问题与建议请提交至 [Issues](https://github.com/djkcyl/farwing/issues)，反馈故障时建议附上双方版本、复现步骤、发生时间及检查后的脱敏诊断包。

OpenUUYC 非网易官方项目。源码公开，但项目整体未采用开源许可证，使用与分发条件见 [LICENSE](LICENSE)。第三方及派生代码保留各自的许可，详见 [THIRD_PARTY_NOTICES](THIRD_PARTY_NOTICES)。

## 鸣谢

感谢以下团队、项目和贡献者为 OpenUUYC 提供的参考、技术基础与开发支持：

- [网易 UU 远程](https://uuyc.163.com/)：本项目的协议兼容目标，也是远程连接功能与交互行为的参考。
- [SudoVDA](https://github.com/SudoMaker/SudoVDA) 与 [Microsoft Windows Driver Samples](https://github.com/microsoft/Windows-driver-samples)：虚拟显示驱动的源码基础，以及虚拟音频驱动的示例参考。
- [FFmpeg](https://ffmpeg.org/)：视频编解码基础算法及硬件解码适配的重要来源。
- [rav1d](https://github.com/memorysafety/rav1d) / dav1d：AV1 软件解码核心及 SIMD 实现。
- [Cisco OpenH264](licenses/openh264-algorithms.txt)：软件编码器的码率控制、屏幕变化检测与运动搜索等算法参考。
- [WebRTC](https://webrtc.googlesource.com/src/+/refs/branch-heads/5481/)、[WebRTC-rs](https://github.com/webrtc-rs/webrtc) 与 [goog_cc](https://github.com/kixelated/goog_cc)：实时传输、音频接收处理与拥塞控制基础。
- Opus / [SpeexDSP](src/media/audio/COPYING.SpeexDSP)：音频编解码与重采样算法。
- egui / [egui-directx11](https://github.com/NekomaruQwQ/egui-directx11)：图形界面与渲染基础。
- [OpenAI](https://openai.com/)：Codex 为本项目的开发提供 AI 编程辅助。
- [sisi0318](https://github.com/sisi0318)：提供两个 Codex x20 账号，支持本项目开发。
- ~~[Tibo（Thibault Sottiaux）](https://x.com/thsottiaux)：感谢他与 Codex 团队提供的额外额度重置。~~

也感谢[项目贡献者](https://github.com/djkcyl/openuuyc/graphs/contributors)及提供测试反馈和改进建议的用户。完整的第三方来源与许可说明见 [THIRD_PARTY_NOTICES](THIRD_PARTY_NOTICES)。
