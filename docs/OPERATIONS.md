# Omarchy Share — 操作手册 (Operations Runbook)

两台 Omarchy 机器做 LAN 键鼠/剪贴板共享的搭建、配对、使用与排障流程。
适用于 Omarchy 4.x + Hyprland,Deskflow 1.26 引擎。

## 1. 角色与拓扑

| 角色 | 含义 | 典型 |
|---|---|---|
| `server` | 插着**物理键鼠**的机器 | 主工作站(本机) |
| `client` | 被远程控制的机器 | 副机/备机 |

- 鼠标从 **server 屏幕右缘** 划出 → 控制 client;从左缘划回。
- 共享方向默认:**server 的键鼠控制 client**;client 无物理键鼠。
- client 在 server 屏幕上的相对位置可改:`devices set-topology`。
- 剪贴板默认**双向**同步(独立于 deskflow 的私有通道,wl-copy/wl-paste)。

## 2. 前置条件(两台机器都要)

```bash
sudo pacman -S deskflow wl-clipboard     # wl-clipboard 用于剪贴板同步
# avahi(mDNS 发现)一般已装;没有则:
sudo pacman -S avahi && sudo systemctl start avahi-daemon
```

client 注入需要(Omarchy 已自带):`libei`、`libportal`、
`xdg-desktop-portal-hyprland`、`libxkbcommon`、`wayland-client`。全程**无需 root**。

## 3. 安装扩展(两台机器都要)

```bash
cd <checkout>/omarchy-share
./install/install.sh                # 全量(默认):portal 后端 + 交互式防火墙
./install/install.sh --role server  # server 机:跳过 portal(永不注入)+ 自动放行防火墙
./install/install.sh --role client  # client 机:全量但跳过防火墙提示
./install/install.sh --no-gui       # 可选:不装 GTK 管理界面/桌面入口
# 对端机器若没有 Rust:cargo build 前先 sudo pacman -S rust
```

角色固定的机器建议用 `--role` 安装:server 版不带 `omarchy-share-portal`
(6.3MB→0,注入后端在 server 上无意义,daemon 源码按 role 直接不启动它);
client 版保留 portal(那是它的输入注入路径,不能省)。
换角色 = 重新跑一次对应 `--role` 的安装(会补/删 portal)。

安装内容:
- 二进制:`omarchy-share`(CLI)、`omarchy-shared`(守护)、`omarchy-share-portal`(注入后端)、`omarchy-share-gui`(GTK4 管理界面)→ `~/.local/bin`
- 用户 systemd 单元 `omarchy-share.service`(随 graphical-session 启停)
- portal 注册文件 `~/.local/share/xdg-desktop-portal/portals/omarchy-share.portal`
- 顶部栏组件(键盘图标:左键=管理界面,右键=`doctor`)
- 桌面入口 `~/.local/share/applications/omarchy-share.desktop`

卸载:`./install/uninstall.sh`(保留配置文件)。

> 栏组件 QML 编辑后若不动:清 `~/.cache/quickshell/qmlcache/` + `omarchy restart shell`。

## 4. 防火墙(server 端必做)

ufw 默认 DROP 入站;不开则 client 连不进来(本机当前缺失此步):

```bash
omarchy-share firewall allow-lan --apply   # 放行 24800(引擎)/24881(控制),限私网网段
omarchy-share firewall status              # 双端口应 ALLOWED
```

端口:引擎 `24800`、控制通道 `24881`(配置 `~/.config/omarchy-share/config.toml` 的 `port`/`ctrl_port`,改动后两边一致)。mDNS 发现默认已放行(224.0.0.0/4)。

## 5. 配对流程(一次性,持久保存)

**A = server(本机),B = client(对端)**

1. A:设置角色(确认已是 server)
   ```bash
   omarchy-share set-role server
   omarchy-share status      # 期望 Status: running,Role: server,Engine: stopped(等 client 属正常)
   ```
2. B 上:
   ```bash
   omarchy-share set-role client
   omarchy-share browse                      # 应列出 A(主机名/IP/ID)
   omarchy-share pair connect <A的主机名或ID>  # 例如 omarchy-share pair connect max
   ```
3. 回到 A:
   ```bash
   omarchy-share pair list                   # 显示 pending 请求 id
   omarchy-share pair approve <pair-id>
   # 不想要的请求:omarchy-share pair reject <pair-id>
   ```
4. 双端 Trust 落盘(控制通道配对 + TLS),除非撤销,否则一直有效。
   撤销:`omarchy-share devices remove <id>`。

配对成功后,**引擎两端自动启动**。

## 6. 验证

```bash
omarchy-share status      # 两端 Engine: running
omarchy-share doctor      # 两端都应输出 READY
```

栏图标状态:灰=daemon 停、正常=分享中、**高亮=daemon 在但引擎停**(如未配对)。

## 7. 日常使用

- 跨屏:server 屏右缘 → client;左缘 → 回。
- 剪贴板:`omarchy-share set-clipboard false` 关闭(默认开、双向)。
- 拓扑:`omarchy-share devices set-topology <设备id> left|right|top|bottom`(或 GUI 的 Devices 页)。
- 引擎重启(不动守护):`omarchy-share restart`。守护启停:`start` / `stop`。
- 日志:`omarchy-share logs`;systemd:`systemctl --user status omarchy-share.service`。

## 8. 排障速查

| 现象 | 原因/处理 |
|---|---|
| 栏图标高亮,`Engine: failed — needs a paired server` | server 端正常待机;或 client 未配对。走第 5 节配对 |
| `browse` 列不出对端 | avahi-daemon 未跑;两端不在同一 VLAN;mDNS 被拦 |
| client `pair connect` 后无反应 | 检查 A 端控制端口 24881 入站(`firewall status`),以及 `pair list` 是否出现 pending |
| 引擎连不上 | 引擎端口 24800 入站未放行(server 端 `firewall allow-lan --apply`);两边端口配置不一致 |
| 配对后仍失败 | `devices remove <id>` 后重新配对;检查 `omarchy-share doctor` 各项 |
| 鼠标到不了 client 端(barrier 不跨) | 上游 deskflow **PR #10079**(未合并):Hyprland 缩放(1.25/1.6/2)下 portal barrier 逻辑像素 vs libei 物理像素错位 → activate→立即 release 循环、光标/键盘卡死。规避:scale 1.0 不可用(会卡住输入);正道:编译含 PR #10079 补丁的 deskflow(master+补丁,2026-08-30 本机手动构建) |
| 栏图标不显示/加载失败 | 查 `journalctl -t omarchy-shell`;QML 缺 `import Quickshell.Io` 会报 `StdioCollector is not a type` |
| 栏组件改了不生效 | 清 qmlcache + `omarchy restart shell`(见第 3 节注) |

## 9. 本部署现状(2026-08-29)

- 本机:`max / 192.168.1.20`,**Role: server**,daemon 运行中,Clipboard: enabled。
  2026-08-29 已用 `install.sh --role server` 重装:本机不再带 portal 后端。
- release 二进制已优化(44→47% 减小):share 1.3M + shared 3.4M + portal 2.9M ≈ 7.6M;
  server-only 安装(无 portal)≈ 4.7M。安装脚本支持 `--role server|client` 与 `--no-gui`。
- **待办**:① 执行 `omarchy-share firewall allow-lan --apply`(本机无免密 sudo,需手动);② 对端机器安装 + `pair connect`;③ 本机 `pair approve`;④ 双端验证 + 真机跨屏测试(项目最后一个验收项)。
- 二进制已装 `~/.local/bin`;栏组件已修(导入 Quickshell.Io + `\uf11c` 图标)。
- 配置:`~/.config/omarchy-share/config.toml`(角色/身份/信任/拓扑/剪贴板/端口)。