<h1 align="center">Rustman</h1>

<p align="center">
  <a href="README.md">English</a> · <strong>简体中文</strong> · <a href="README.de.md">Deutsch</a>
</p>

<p align="center">
  <strong>在原生桌面应用中调试 API、查看实时通信、连接工业设备，工作区数据保存在本地。</strong><br>
  发送请求，模拟对端，再把这次交互保存为可重复运行的检查。
</p>

<p align="center">
  <strong><a href="https://github.com/hinextxx/Rustman/releases/latest">下载 Rustman</a></strong> ·
  <a href="#快速上手">快速上手</a> ·
  <a href="#界面语言">界面语言</a> ·
  <a href="#功能亮点">功能亮点</a> ·
  <a href="#客户端截图">客户端截图</a> ·
  <a href="#支持的协议">支持的协议</a> ·
  <a href="docs/examples/README.md">示例</a> ·
  <a href="https://github.com/hinextxx/Rustman/actions/workflows/rust.yml">构建状态</a> ·
  <a href="#star-历史">Star 历史</a>
</p>

<p align="center">
  <a href="https://github.com/hinextxx/Rustman/actions/workflows/rust.yml"><img alt="构建与验证" src="https://github.com/hinextxx/Rustman/actions/workflows/rust.yml/badge.svg?branch=main"></a>
  <a href="https://github.com/hinextxx/Rustman/releases/latest"><img alt="最新正式版" src="https://img.shields.io/github/v/release/hinextxx/Rustman?style=flat-square&amp;label=release"></a>
  <a href="https://github.com/hinextxx/Rustman/stargazers"><img alt="GitHub 星标" src="https://img.shields.io/github/stars/hinextxx/Rustman?style=flat-square"></a>
  <a href="#快速上手"><img alt="macOS、Windows 和 Linux" src="https://img.shields.io/badge/macOS%20%C2%B7%20Windows%20%C2%B7%20Linux-5651b9?style=flat-square"></a>
</p>

<p align="center">
  <a href="rust-toolchain.toml"><img alt="Rust 1.100.0" src="https://img.shields.io/badge/Rust-1.100.0-b84b23?style=flat-square"></a>
  <a href="Cargo.toml"><img alt="GPUI Kit 1.1.0" src="https://img.shields.io/badge/GPUI_Kit-1.1.0-147877?style=flat-square"></a>
  <a href="Cargo.lock"><img alt="GPUI Fast 0.1.24" src="https://img.shields.io/badge/GPUI_Fast-0.1.24-147877?style=flat-square"></a>
  <a href="LICENSE"><img alt="MIT 许可证" src="https://img.shields.io/badge/License-MIT-2563ac?style=flat-square"></a>
</p>

[![已保存的 REST 请求包含设备遥测查询参数，下方展示格式化的 200 OK JSON 响应](docs/images/rest.png)](docs/images/rest.png)

<p align="center"><em>对照请求查看设备遥测数据。所有截图均使用本地演示数据。</em></p>

## 功能亮点

- **三种界面语言。** 英语、简体中文和德语可即时切换，每个工作区都会记住自己的语言设置。
- **调试 API。** 编辑 REST 请求，浏览 GraphQL 模式，或通过 gRPC 反射调用流式方法。将请求保存到集合，复用环境变量、Cookie 和脚本。
- **查看实时通信。** 检查 WebSocket 帧、SSE 事件、Socket.IO 消息和 MQTT 主题。还可在同一应用内收发 CoAP、原始 TCP、UDP 和串口数据。
- **模拟对端。** 自定义 HTTP 响应，体验 WebSocket 回显，或启动可编辑寄存器的 Modbus 站点。客户端与服务端分别配置，独立启停。
- **监测设备。** 整理工业点位，监测 OPC UA 数值，绘制趋势图。连接真实硬件前，可以先用本地模拟器熟悉操作。
- **在 CI 中重复验证。** 保存断言和提取规则，在桌面端运行场景，再用无界面的 Runner 生成 JSON 和 JUnit 报告。
- **数据保存在本地。** 独立的存储进程将工作区数据写入 Turso。支持预览从 cURL、Postman 和 OpenAPI 导入的内容，也可以备份工作区。

## 客户端截图

点击截图可查看原图。以下示例使用 Rustman 的 macOS 原生界面和本地服务。

| GraphQL · 模式浏览器 | gRPC · 服务反射 |
| :--- | :--- |
| [![StationOverview 查询、QueryRoot 模式浏览器与 JSON 响应](docs/images/graphql-client.png)](docs/images/graphql-client.png) | [![通过反射发现 gRPC Echo 方法，查看 JSON 请求和成功响应](docs/images/grpc-client.png)](docs/images/grpc-client.png) |
| 一边编辑查询，一边浏览模式并检查返回字段。 | 发现方法、验证消息，查看响应内容、响应头和尾部元数据。 |

| WebSocket · 实时消息 | Modbus TCP · 点表与趋势 |
| :--- | :--- |
| [![以 JSON 发送泵压数据，通信日志中可见对应的 WebSocket 回显](docs/images/websocket-client.png)](docs/images/websocket-client.png) | [![Modbus 客户端轮询两个单元上的四个点位，分别绘制三条趋势曲线](docs/images/modbus-trends.png)](docs/images/modbus-trends.png) |
| 对照编辑器、通信日志和服务器回显，跟踪一条 JSON 消息的往返过程。 | 对比原始值和换算值，分别查看温度、压力和速度曲线。 |

### 本地服务

| [网络服务](docs/local-network-services.md) | [工业服务](docs/industrial-local-services.md) |
| :--- | :--- |
| [![在本地回环端口上运行的 HTTP 服务，支持配置路由](docs/images/services.png)](docs/images/services.png) | [![Modbus TCP 模拟器包含温度、压力、线速度和使能点位](docs/images/industrial.png)](docs/images/industrial.png) |
| 配置路由并复制正在运行的服务地址。 | 修改模拟 Modbus TCP 设备的点位值。 |

## 快速上手

从 [GitHub Releases](https://github.com/hinextxx/Rustman/releases) 下载适合你系统的安装包。打开前，请将文件的 SHA-256 与同一版本的 `SHA256SUMS` 进行比对。

| 平台 | 文件名后缀 | 安装方法 |
| --- | --- | --- |
| macOS · Apple 芯片 | `macos-arm64.dmg` | 打开磁盘映像，将 **Rustman** 拖入 **应用程序** 文件夹，然后推出磁盘。 |
| macOS · Intel | `macos-x86_64.dmg` | 下载 Intel 版磁盘映像，按上述步骤安装。 |
| Windows · x64 | `windows-x86_64.zip` | 完整解压文件夹，运行 `rustman.exe`。 |
| Linux · x86-64 | `linux-x86_64.tar.gz` | 解压文件夹，在 X11 会话中运行 `./rustman`。此版本基于 Ubuntu 24.04 构建。 |

在 Mac 上打开 **关于本机**，查看设备使用的是 Apple 芯片还是 Intel 处理器。可通过 `shasum -a 256 Rustman-*.dmg` 校验文件。Windows 用户可在 PowerShell 中运行 `Get-FileHash Rustman-*.zip`，Linux 用户可运行 `sha256sum Rustman-*.tar.gz`。

macOS 应用采用临时签名，未经 Apple 公证。Windows 和 Linux 压缩包未签名，操作系统可能会阻止应用启动。使用便携版时，请将所有辅助程序与主程序放在同一目录。Windows 和 Linux 已配置自动打包和工作流验证，目前仅在 macOS 上进行桌面交互验证。

### 软件更新

从 **v0.1.2** 起可以在应用内更新。使用 v0.1.1 或更早版本时，请从上表选择安装包或便携版压缩包，手动安装一次最新正式版。`.full.tar.gz` 和 `.delta.tar.gz` 文件由更新器使用。

打开 **设置 → 常规 → 软件更新**，可手动检查正式版，也可关闭当前工作区的启动检查。查看更新说明后，点击 **下载更新**，准备好时再选择 **安装并重启**。Rustman 会验证发布清单的签名，优先使用与当前版本匹配且更小的增量包，必要时自动回退到完整更新包。请保留原有的 `Rustman.app` 或 `Rustman` 目录名，将个人文件放在安装目录之外。[更新与恢复指南（英文）](docs/release/software-updates.md)

### 界面语言

从 **v0.1.1** 开始，点击侧边栏的齿轮图标，在第一组设置中选择语言。点击下方截图，查看同一个 REST 请求在三种语言下的界面。

| English | 简体中文 | Deutsch |
| :--- | :--- | :--- |
| [![REST editor in English](docs/images/rest-en.png)](docs/images/rest-en.png) | [![简体中文 REST 请求编辑器](docs/images/rest-zh-CN.png)](docs/images/rest-zh-CN.png) | [![REST-Editor auf Deutsch](docs/images/rest-de.png)](docs/images/rest-de.png) |
| Settings → General → Language | 设置 → 常规 → 语言 | Einstellungen → Allgemein → Sprache |

选择 **跟随系统** 后，Rustman 会在启动时优先使用系统偏好列表中受支持的语言，找不到匹配项时使用英语。切换语言不影响请求内容、脚本、协议值和已保存的名称。部分诊断信息和第三方控件仍使用英语。

### 从源码构建

在 Mac 上安装 Xcode 及其命令行工具、Python 3 和 [rustup](https://rustup.rs/)。启动脚本会使用项目指定的 Rust 工具链，一起构建桌面应用及其后台进程。

```sh
git clone https://github.com/hinextxx/Rustman.git
cd Rustman
./scripts/rustman/run-dev.sh
```

### 发送第一个请求

直接在 Mac 上运行客户端和服务端即可体验一次完整请求，无需外部 API 或凭据。

1. 打开 **网络服务 → HTTP**，保留默认地址 `127.0.0.1:0`，点击 **启动**。系统会自动分配可用端口。
2. 复制界面显示的 **Hello** 地址。在 **REST** 中新建 **GET** 请求，粘贴 URL 并点击 **发送**。
3. 确认响应状态为 **200 OK**，内容为 `{"message":"Hello from Rustman"}`。可以继续查看响应头，或将请求保存到集合。
4. 结束后停止 HTTP 服务。如果下次启动时端口发生变化，请重新复制 URL。

### 重复运行测试场景

在 **集合** 中将 [ci-workflow.json](docs/examples/ci-workflow.json) 作为工作流包导入。打开 **运行集合**，加载 **CI smoke**，点击 **运行**。示例会自行启动 HTTP 服务，检查返回的状态码是否为 `201` 并校验一个 JSON 值，随后停止服务。两项断言都应通过。

对应的命令行操作请参阅 [无界面 Runner 示例](docs/examples/README.md)。[更多示例](docs/examples/daily-workflows/README.md)涵盖 MQTT、SSE、OPC UA 和 Modbus。

> [!IMPORTANT]
> 已保存的请求、历史记录、脚本和导出文件中可能包含明文凭据。演示时请使用一次性凭据，共享工作区数据前请阅读[凭据存储说明](docs/design/credential-persistence.md)。

## 支持的协议

每个客户端都可以连接独立的对端。最后一列列出可在 Rustman 中独立启动的本地服务，供实验使用。传输方式、安全选项和操作限制详见[能力矩阵](docs/capabilities.md)。

| 协议 | 客户端功能 | 本地服务 |
| --- | --- | --- |
| HTTP / HTTPS (REST) | 请求、身份验证、脚本、Cookie 和响应检查 | 自定义路由、响应序列和可选的双向 TLS |
| GraphQL | 内省、查询、变更和订阅 | 固定模式，支持查询、变更和一项订阅 |
| gRPC | 通过反射或导入 `.proto` 发现服务，支持一元调用和三种流式调用 | 反射、演示方法和部分自定义响应 |
| WebSocket / WSS | 文本帧和二进制帧、子协议和通信检查 | 通过 WS 提供回显、推送和手动触发的事件 |
| Server-Sent Events (SSE) | 事件筛选与重连 | 事件流和手动触发的事件 |
| Socket.IO | 命名空间、事件和确认 | 事件服务器和手动触发的事件 |
| MQTT | 发布与订阅，检查消息载荷和确认 | 实验性消息代理，消息投递的 QoS 支持有限 |
| CoAP | UDP 请求、分块传输与 Observe 观察 | 可配置的资源 |
| TCP / UDP | 文本和十六进制载荷，限制接收日志长度 | TCP 监听器与 UDP 应答器 |
| 原始串口 | 组帧、按字节收发和限量读取 | 需连接外部串口设备 |
| Modbus TCP / RTU | 寄存器、线圈、点表、轮询和趋势图 | 设备模型和动态数值 |
| OPC UA | 浏览节点、读写数值和监测订阅 | 节点和模拟值 |
| EtherNet/IP · Siemens S7 · Omron FINS · Mitsubishi MC | 各协议的标签或地址、点表和部分读写操作 | 每种协议均有独立的模拟器 |
| BACnet/IP | 浏览对象、检查属性和监测数值 | 对象和属性模型 |

### 实验性协议

请在可信的实验环境中使用以下功能。本地回环检查通过仅代表本次本地通信成功。实际使用前，请先连接目标对端验证所需操作。

| 实验性功能 | 当前支持范围 |
| --- | --- |
| [NATS](docs/design/nats-core-workspace.md) | 连接已有资源的外部消息代理，支持核心消息收发和部分 JetStream 操作 |
| [Redis](docs/design/redis-debugging.md) | 支持按类型读取、PubSub 和经复核的单键写入。可通过 IP 地址使用 TLS、可选的双向 TLS 和仅在当前会话有效的 ACL 凭据，也可以在可信网络中使用匿名明文连接。 |
| [SNMP](docs/snmp-workflows.md) | v2c 数值型 OID 读取、只读代理，以及有限的 Trap 和 Inform 操作 |
| [DL/T 645-2007](docs/capabilities.md) | 通过串口或透明 TCP 执行只读操作，支持本地电表模拟 |
| [IEC 104](docs/capabilities.md#iec-104) | 在可信实验环境中接收遥测数据，可主动启用直接控制。本地站点的控制完成流程尚未验证。 |

## 使用指南

| 任务 | 相关文档（英文） |
| --- | --- |
| 熟悉桌面界面 | [快捷键和集合](docs/release/desktop-guide.md) · [连接设置](docs/release/connection-settings.md) |
| 连接客户端或启动服务 | [客户端和服务端操作指南](docs/client-service-quickstart.md) · [本地 HTTP 示例](docs/release/getting-started.md) |
| 查看工业数据 | [点表](docs/industrial-point-lists.md) · [趋势图](docs/industrial-trends.md) |
| 自动运行工作流 | [运行配置](docs/design/reusable-workflows.md) · [场景运行器](docs/design/scenario-workflows.md) |
| 迁移工作区 | [备份与恢复](docs/design/workspace-backup.md) |

<details>
<summary><strong>架构与开发</strong></summary>

桌面应用和无界面的 Runner 共用应用服务。桌面应用分别管理存储、工业通信、模拟和脚本进程。

| 组件 | 源码 |
| --- | --- |
| 原生视图、状态与展示 | [桌面应用](src/gui) |
| 命令行与执行器组装 | [Runner](rustman-core/apps/rustman-runner) · [Runner 宿主](rustman-core/crates/rustman-runner-host) |
| 用例、会话与端口 | [应用层](rustman-core/crates/rustman-application) · [协议运行时](rustman-core/crates/rustman-protocol-runtime) |
| 传输适配器与本地服务 | [网络](rustman-core/crates/rustman-network) · [模拟器](rustman-core/crates/rustman-simulator) |
| 工业客户端与模拟器 | [工业协议](rustman-iot) |
| 本地数据库与持久化 | [存储](rustman-storage) |

在仓库根目录中获取锁定版本的依赖，并运行开发检查。

```sh
bash scripts/rustman/verify-quality.sh fetch
bash scripts/rustman/verify-dev.sh all
```

共享构建路径和数据隔离方式详见[开发指南](docs/development-paths.md)。制作 macOS 安装包时，先运行 `scripts/rustman/build-release.sh`，再运行 `scripts/rustman/package-macos.sh`。

</details>

## Star 历史

<a href="https://www.star-history.com/?repos=hinextxx%2FRustman&amp;type=date&amp;legend=top-left">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/chart?repos=hinextxx/Rustman&amp;type=date&amp;theme=dark&amp;legend=top-left">
    <img alt="Star History 展示的 Rustman 星标数变化" src="https://api.star-history.com/chart?repos=hinextxx/Rustman&amp;type=date&amp;legend=top-left" width="100%">
  </picture>
</a>

## 致谢

**Rustman 的设计灵感来自 [Hoppscotch](https://github.com/hoppscotch/hoppscotch)。** 感谢 Hoppscotch 团队和所有贡献者。你们的请求编辑器和 API 测试流程启发了 Rustman 的桌面界面设计。

## 许可与署名

Rustman 源自 Julien Caposiena 和其他贡献者开发的 [ATAC](https://github.com/Julien-cpsn/ATAC)。[LICENSE](LICENSE) 保留了原始版权声明和 MIT 许可证。各第三方组件沿用各自的许可证和声明，详见[工业协议第三方声明](rustman-iot/THIRD_PARTY_NOTICES.md)和[依赖清单](docs/design/dependency-maintenance.md)。
