# eul-rs

macOS 菜单栏系统监控工具，使用 **Rust + Tauri 2** 构建，面向 Apple Silicon 原生适配。点击菜单栏图标呼出轻量浮层面板，实时查看 CPU、内存、电池、网络、磁盘、温度/风扇与进程状态。

## 功能特性

- **菜单栏实时信息**：以自定义渲染文本在状态栏展示关键指标，1 秒刷新一次。
- **CPU**：总体使用率与 60 点趋势折线、每核心柱状图、系统/用户/Nice 占比、1/5/15 分钟负载、运行时间与频率。
- **内存**：已用/总计、App / 联动（Wired）/ 被压缩 / 已缓存 / 可用、Swap 使用情况。
- **电池**：电量、充放电状态与功率、健康度、循环次数、温度、预计剩余/充满时间（台式机或无电池设备自动隐藏）。
- **网络**：默认路由接口优先，显示上下行实时速率与累计流量，自动过滤虚拟网卡。
- **磁盘**：各卷容量、可用空间与使用率。
- **温度 / 风扇**：通过 IOKit 直读 Apple SMC，展示 CPU / GPU / 电池温度与风扇转速；SMC 不可用时自动隐藏该区块。
- **进程**：CPU、内存占用 Top 8，支持一键结束进程（× 按钮）。

## 交互方式

| 操作 | 行为 |
| --- | --- |
| 左键点击菜单栏图标 | 切换浮层面板显示/隐藏 |
| 面板失去焦点 / `Esc` | 隐藏面板 |
| 右键点击菜单栏图标 | 打开菜单，选择「退出 eul-rs」 |

应用以 `Accessory` 策略运行，不显示 Dock 图标，常驻菜单栏。

## 目录结构

```text
eul-rs/
├── src-tauri/
│   ├── Cargo.toml          # Rust 依赖与发布构建配置
│   ├── tauri.conf.json     # Tauri 2 应用与打包配置
│   ├── Info.plist          # macOS Bundle 配置
│   ├── build.rs            # tauri-build 入口
│   ├── icons/              # 应用图标
│   └── src/
│       ├── main.rs         # 入口、Tray 与窗口定位、Tauri 命令
│       ├── stats.rs        # 1 秒采集循环与快照构建
│       ├── battery.rs      # 电池信息读取
│       ├── smc.rs          # IOKit SMC FFI（温度/风扇）
│       ├── sys_extra.rs    # CPU 时间片与 vm_memory 细分
│       └── tray_text.rs    # 菜单栏文本渲染
└── ui/                     # 原生 HTML / CSS / JS 面板（frontendDist）
    ├── index.html
    ├── style.css
    └── app.js
```

## 构建与运行

### 环境要求

- macOS 11.0 及以上，推荐 Apple Silicon（SMC 温度/风扇键按 Apple Silicon 分类，含 Intel 兼容探测）
- Rust 稳定版工具链与 Xcode Command Line Tools
- 如需打包 `.app`，安装 [Tauri CLI v2](https://v2.tauri.app/)

### 开发运行

```bash
cd src-tauri
cargo run
```

### 打包 .app

```bash
cd src-tauri
cargo tauri build
```

产物位于 `src-tauri/target/release/bundle/macos/`。

### 诊断命令

可执行文件内置三个自检参数，便于排查采集与传感器问题：

```bash
./target/debug/eul-rs --dump                 # 输出一份完整 JSON 状态快照并退出
./target/debug/eul-rs --tray-test            # 生成菜单栏文本样例 PNG 到 /tmp
./target/debug/eul-rs --smc-keys [prefix]    # 列出匹配的 SMC 键及读数
```

## 技术要点

- **采集架构**：后台线程每秒刷新一次系统快照，写入 `Arc<Mutex<Value>>`，前端通过 `get_stats` 命令每秒拉取一次；磁盘与默认路由接口每 30 秒刷新。
- **原生系统读取**：`sysinfo 0.33` 负责 CPU/内存/磁盘/网络/进程，`battery 0.7.8` 负责电池，`smc.rs` 通过 IOKit `IOConnectCallStructMethod` 直读 SMC（无第三方命令行依赖）。
- **窗口行为**：透明无边框、置顶、不可调整大小；根据点击位置与屏幕尺寸计算面板坐标，处理 Cocoa 坐标系翻转。
- **前端**：无构建步骤，纯原生 HTML/CSS/JS 作为 Tauri `frontendDist`。

## 已知限制

- 主要面向 Apple Silicon Mac；不同机型的 SMC 键名存在差异，部分温度项可能显示为 `—`。
- 结束进程命令依赖当前进程权限，系统保护进程无法结束。
- 当前尚未附带 LICENSE 文件，如需开源分发请自行补充许可协议。
