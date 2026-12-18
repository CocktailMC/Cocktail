<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="logo-dark.svg">
    <img src="logo.svg" width="360" alt="Cocktail Manager">
  </picture>
</p>

<h1 align="center">Cocktail Manager</h1>

<p align="center">
  单机多实例的 Minecraft 控制面，兼通用 Unit 平台<br>
  <sub>AT-D（Developer Acceptance Testing）· 26Q4.08.AT-D.01 · Apache-2.0</sub>
</p>

<p align="center">
  <img src="https://ziadoua.github.io/m3-Markdown-Badges/badges/Rust/rust1.svg" alt="Rust" height="30">
  <img src="https://ziadoua.github.io/m3-Markdown-Badges/badges/React/react1.svg" alt="React" height="30">
  <img src="https://ziadoua.github.io/m3-Markdown-Badges/badges/ViteJS/vitejs1.svg" alt="Vite" height="30">
  <img src="https://ziadoua.github.io/m3-Markdown-Badges/badges/TypeScript/typescript1.svg" alt="TypeScript" height="30">
  <img src="https://ziadoua.github.io/m3-Markdown-Badges/badges/SQLite/sqlite1.svg" alt="SQLite" height="30">
  <img src="https://ziadoua.github.io/m3-Markdown-Badges/badges/Docker/docker1.svg" alt="Docker" height="30">
</p>

Cocktail Manager 是一个自托管的 Minecraft 服务器控制面：Rust 后端管理进程、容器、文件、备份与 JRE，React 管理端提供 Web 界面与实时事件通道。首次部署可选择 PostgreSQL（推荐）、SQLite 或 MySQL，数据库保存管理员、实例、Unit、Job、计划任务与审计记录。

- **控制面 + 管理端**：`cocktail-control`（Axum 0.8 + PostgreSQL / SQLite / MySQL）提供 HTTP/WebSocket API、鉴权与静态站点；`admin/` 是 React SPA。
- **单机多实例**：一台机器管理多个实例；控制面重启后热接管仍在运行的进程/容器，不把运行中实例误报为已停止。
- **通用 Unit 平台**：Minecraft 之外的长期服务可以按 `process` / `container` Driver 作为 Unit 管理，动作经 Job 状态机执行。
- **Windows 与 Unix 双形态**：Windows 用 embedded runtime + 命名管道；Unix 默认 detached runtime + systemd 双服务。
- **当前阶段**：AT-D（Developer Acceptance Testing，开发者验收测试）。**功能冻结自 2026-12-17 起生效**，只接受缺陷 / 安全 / 数据完整性 / 兼容性 / 验收与文档修复及经维护者批准的例外（见 [docs/feature-freeze.md](docs/feature-freeze.md)）。目标版本 `26Q4.08.AT-D.01` **尚未发布**，最新公开版本为 `v26Q4.07.DT.01`；多节点与容器路径仍是半成品，没有 HA，不要按生产级高可用产品评估。

版本由发布流水线从 git tag 计算并注入 `Cargo.toml` / `admin/package.json` 与 `/health`；本地工作树 semver 为 `26.4.8-AT-D-01`（映射到产品版本 `26Q4.08.AT-D.01`）。发布 / 打 tag 由维护者在 GitHub Actions 手动执行，见 [docs/development.md](docs/development.md)。

---

## 阶段与验收（AT-D）

| 材料 | 内容 |
|:---|:---|
| [docs/feature-freeze.md](docs/feature-freeze.md) | 冻结日期（2026-12-17）、AT-D 冻结范围、延期项、允许 / 禁止的变更、冻结例外流程与 AT / BT 冻结关系 |
| [docs/acceptance.md](docs/acceptance.md) | AT-D 验收计划与矩阵：检查 ID、预期行为、方法、证据位置、Windows / Linux 口径、退出标准、已接受限制与升级 / 迁移检查 |
| [docs/acceptance-report.md](docs/acceptance-report.md) | Windows 本机验收的实际结果、缺陷与结论（QA 维护；结果不复制到计划文档） |
| [docs/releases/26Q4.08.AT-D.01.md](docs/releases/26Q4.08.AT-D.01.md) | 本版本发布说明：变更、已知问题、升级注意与 AT-D 入口批准行（也是 GitHub Release 正文来源） |

- AT-D 入口已获维护者批准（2026-12-17）；Windows 开发者验收最终结果 **33 PASS / 0 FAIL / 24 SKIP**（277/277 checks），验收提交 `039b9de` 已推送到 `main`，CI 检查全绿（[报告](docs/acceptance-report.md)）。但 **tag / GitHub Release 尚未创建**；发布需维护者在 Actions 手动运行 `DT release`（`confirm=release`、`stage=AT-D`、`bump=major`、`minor=01`）。
- 本环境只有 Windows：**不声称** Docker / Podman 已真实验证，也**不声称** Linux 已本地验证；Linux 仅有 CI `ubuntu-latest` 的测试与工作流覆盖。验收环境边界见 [docs/acceptance.md](docs/acceptance.md)。
- README 的能力表区分“AT-D 冻结范围内”的能力与其已知缺陷；“冻结范围外 / 延期”单列，不作为 AT-D 通过条件。

---

## 平台与运行时支持

| 平台 | 运行时模式 | 安装与服务 | 权限要求 | 验证状态 |
|:---|:---|:---|:---|:---|
| Windows 10/11 x64 | **embedded**：控制面以子进程 + stdin/stdout JSON-RPC 拉起 `cocktail-init`；detached 在该平台被禁用 | 便携 zip（`Start-Cocktail.cmd`）；MSI 为可选产物（需 WiX） | 防火墙拉黑与踢连接需要以管理员运行 | 一等支持：CI `windows-latest` 单测 + zip 构建/健康探活 |
| Linux x86_64 / aarch64 | **detached**：控制面通过 Unix socket 连接 `cocktail-runtime --serve`；设 `COCKTAIL_RUNTIME_EMBEDDED=1` 可强制 embedded | deb / rpm + systemd 双服务（`cocktail-control.service`、`cocktail-runtime.service`） | 安装与防火墙规则需要 root / sudo | x86_64：CI `ubuntu-latest` 单测 + deb 安装冒烟；aarch64 仅打包脚本支持（未实测） |
| Docker / Podman | 容器实例与 `container` Driver 通过引擎 API 管理 | 由容器引擎托管，控制面只下发动作 | 需可访问 Docker/Podman socket（`DOCKER_HOST` 可覆盖） | **未实测**：CI 不覆盖容器路径，见“已知限制” |

运行时管理器（`cocktail-runtime`）在 Unix 上独立于控制面存活：控制面重启或崩溃不会停止实例监督；需要显式停止时执行 `cocktail-control stop-runtime`。Windows 没有 detached 模式，控制面重启后通过命名管道继续向已运行进程写控制台。

---

## 能力总览

状态口径：**可用** = 已实现且主路径可用；**有缺陷** = 可用但存在已知语义/边界问题；**仅检测** = 只读能力；**未接线** = 代码在 `experimental/`，不参与编译；**延期** = 明确不在 AT-D 验收范围。未列出的能力不作承诺。

下面各表是 **AT-D 冻结范围内**的能力（验收对象，见 [docs/feature-freeze.md](docs/feature-freeze.md) 与 [docs/acceptance.md](docs/acceptance.md)）。范围内的“有缺陷”项是已知问题，不因进入 AT-D 而消失；实际验证状态与缺陷处置以 [docs/acceptance-report.md](docs/acceptance-report.md) 为准。冻结范围外的内容单列在“冻结范围外 / 延期”中，不作为 AT-D 通过条件。

### 实例与运维

| 能力 | 状态 | 说明 |
|:---|:---|:---|
| 实例 CRUD / 启停 / 重启 / 优雅 `stop` / 装核 | 可用 | 删除只移除记录并停止进程，不删数据、备份与计划任务 |
| 控制面热接管 | 可用 | 认回仍在运行的进程/容器；Windows 走命名管道，Unix 由 detached runtime 监督 |
| 控制台 WebSocket + 命令 + 事件中心 | 可用 | 断线自动重连并回填日志；`/events/ws` 推送状态、指标与下载进度 |
| 指标 | 可用 | CPU / 内存 / 玩家数；TPS 依赖核心输出，Vanilla 常取不到 |
| 文件管理 | 可用 | 浏览 / 编辑 / 上传 / 下载 / mkdir；上传下载全量内存缓冲，body 上限 2 GiB |
| 世界与备份 | 有缺陷 | 导出与下载都写 `data/exports/<instance>/`（随机后缀、24h 清理），与备份隔离；恢复要求实例已停止，先做运行时观测与自动快照（快照失败取消恢复；快照不覆盖被恢复的备份），先完整解压再原子替换、失败回滚；备份 / 恢复 / 删除 / 预览拒绝路径穿越 ID（400 `非法备份名`）；世界重置 API 仍直接删目录、无服务端确认（管理端要求输入名称）；备份仅本地 zip，大文件全量内存缓冲 |
| 计划任务与自动化 | 可用 | 定时备份 / 重启 / 指令；失败按 60s 重试，连续 5 次自动停用并写审计 / 面板事件；计划任务及其 `next_run` / `enabled` 随控制面状态写入数据库事务；失败计数与健康状态仅进程内（重启清零） |
| 玩家管理 | 可用 | kick / ban / op / 白名单 / RCON；玩家名与 RCON 命令动词已加白名单校验 |

### 通用 Unit 与 Job

| 能力 | 状态 | 说明 |
|:---|:---|:---|
| Unit CRUD / 激活 / 停用 / 日志 / 模板 / `process` Driver | 可用 | `/api/v1/system/units*`、`/unit-templates`、`/unit-drivers`；UI 为“Units / Job”控制台（列表/日志/模板只读，启停、动作与 Job 取消可用，无创建/编辑表单）；process Driver 支持 command / args / port / `stop_mode`，停止默认优雅 |
| `container` Driver | 有缺陷 | docker / podman；workdir 需绝对路径；`stop_mode/grace_secs` 目前只作控制面预算；容器日志采集未实现；未实测 |
| 就绪探针与自动重启 | 可用 | TCP 5s 就绪探针；重启退避 2/4/8…上限 60s；attempts 仅存进程内，控制面重启清零 |
| Job 状态机 / deadline / 取消 | 可用 | 13 态；默认预算 1800s（`COCKTAIL_JOB_TIMEOUT_SECS`）；运行中取消为 best-effort |

> 注意：`units` 表当前仍是 `instances` 的投影（只读），通用 Unit 的主数据能力要等 P3b；不要把 Unit 页理解为完整替代实例域。

### 内容与插件

| 能力 | 状态 | 说明 |
|:---|:---|:---|
| 内容仓库与插件管理 | 可用 | Modrinth / Hangar / Spiget 搜索安装；插件 / Mod 启停与上传 |
| `server.properties` 表单 | 有缺陷 | 全量重写会丢注释；运行中改端口会漂移 |
| WASM 插件 / .NET 宿主 / 扩展中心 | 可用 | watchdog / speclint / gameops / esplus 默认进程内（Extism）；可选 `.NET` 宿主由 `COCKTAIL_PLUGIN_HOST` 指定；扩展中心支持运行期 reload，插件表单可渲染类型有限；插件包无签名 |

### 网络与安全

| 能力 | 状态 | 说明 |
|:---|:---|:---|
| netops 规则 / 全局网络 / 机群批量操作 | 可用 | Windows 需管理员；IPv6 即时踢连接缺失 |
| 五档 RBAC + 受限 `plugin` 角色 | 可用 | `admin` 无用户管理、无节点增删、无 2FA 管理 |
| 登录 / 2FA / 限流 / CSRF / 机器 Token | 可用 | 细节见“安全与边界”；`COCKTAIL_API_TOKEN` 为 owner 级，插件 Token 对应受限 `plugin` 角色 |

### 平台与生态

| 能力 | 状态 | 说明 |
|:---|:---|:---|
| 多节点 Agent / 节点页 | 有缺陷 | 心跳 + 命令下发；无 seq/ack 持久化、无心跳超时、agent 重启不 adopt；节点离线 120s 回收 Starting/Stopping |
| 更新检查 | 仅检测 | `/update/status` 与资产列表；无自动升级，`cocktail update --channel=` 不存在 |
| 视频教程 | 有缺陷 | 进度为内存态，列表进度恒 0 |
| 社区（封禁 / 工单 / 排行榜） | 可用 | 玩家自助门户未实现 |
| JRE 管理 | 可用 | 下载 / 部署 / 缓存命中时 `java -version` 校验；本环境未做真实 JRE 下载验证 |

**未接线能力**：自定义 RBAC、SSO/OIDC/LDAP、workflow 引擎、内容寻址备份与 S3/WebDAV、Prometheus/告警/诊断、Webhook 重试、OpenAPI 生成、i18n 等代码位于 [`experimental/`](experimental/README.md)，不参与编译，产品中不可用。

### 冻结范围外 / 延期（不作为 AT-D 通过条件）

| 项 | 现状 / 原因 | 计划节点 |
|:---|:---|:---|
| P3b 原生 Unit 主数据、创建 / 编辑表单 | `units` 仍是 `instances` 的只读投影；Unit 页为只读控制台 | 后续版本线 |
| 多节点 / Agent 加固 | 命令 seq/ack 无持久化、无心跳超时、agent 重启不 adopt；节点离线 120s 回收 `Starting` / `Stopping` | AT / BT-D |
| Docker / Podman 全量验证 | 本环境无 Docker / Podman；容器实例与 `container` Unit 的 attach stdin、stop+remove、podman 兼容、workdir 绝对路径、日志采集均**未实测**，代码修复不等于已验证 | BT-D |
| `experimental/` 模块接线 | 自定义 RBAC、SSO / OIDC / LDAP、workflow、S3 / WebDAV、内容寻址备份、Prometheus / 告警 / 诊断、Webhook 重试、OpenAPI、i18n 不参与编译 | 后续版本线 |
| SSO / RBAC 扩展、S3 / WebDAV 备份 | 未接线；备份只支持本地 zip | 后续版本线 |
| 控制面高可用（HA）、多副本、事务 DAG、Allocator | PostgreSQL / MySQL 支持数据库主备连接切换；多控制面协调、事务 DAG、Allocator 仍在路线图中 | 路线图 |
| 自动升级 | 更新检查仅检测，无下载 / 安装 / 回滚闭环 | 后续版本线 |
| 社区玩家自助门户 | 未实现 | 后续版本线 |
| Unit Driver 表单、依赖图、Job 时间线（P7） | 未实现 | 后续版本线 |
| Linux 本地验收 | 本环境只有 Windows；Linux 仅有 CI `ubuntu-latest` 测试与工作流定义 | AT / BT-D |
| MSI 完整安装验证 | MSI 为可选产物、需 WiX；CI 不作为门禁 | RC-D |
| 视频教程进度持久化、默认监听收紧、`?token=` 短时票据、登录锁定落库、Windows 密钥 ACL、插件签名、自实现加密第三方审计 | 评审 P2 / 安全边界项，未纳入 AT-D 范围修复 | AT / BT / RC-D |

---

## 快速开始

### 开发启动

需要 Rust stable 与 Node.js 22+。

```bash
cargo run -p cocktail-control          # 控制面 http://127.0.0.1:11011
cd admin && npm install && npm run dev # 管理端 http://127.0.0.1:5173，代理 /api 与 WS
```

首次打开管理端进入初始化向导，创建最高管理员；之后用该账号登录。本地调试建议显式设置 `COCKTAIL_BIND=127.0.0.1:11011`。

### 自动安装

安装器需要 Python 3.11+。默认自动选择最新已发布版本（包含预发布版本）的匹配制品，校验 SHA-256 后安装。若没有当前操作系统或架构的制品，则编译源码。

Linux / macOS：

```bash
sh scripts/install.sh                         # 自动选择安装方式
sh scripts/install.sh --mode download --start # 下载并启动
sh scripts/install.sh --mode source           # 编译当前工作树并安装
sh scripts/install.sh --system --start        # Linux deb/rpm，启用并启动 systemd 服务
```

Windows（PowerShell）：

```powershell
.\scripts\install.ps1
.\scripts\install.ps1 --mode download --start
.\scripts\install.ps1 --mode source
```

也可以只获取安装器，无需先下载整个源码仓库：

```bash
curl -fLo install.py https://raw.githubusercontent.com/CocktailMC/Cocktail/main/scripts/install.py
python3 install.py --mode auto
```

```powershell
Invoke-WebRequest https://raw.githubusercontent.com/CocktailMC/Cocktail/main/scripts/install.py -OutFile install.py
py -3 install.py --mode auto
```

源码编译需要 Rust/Cargo（支持 edition 2024）、Node.js 22+、npm、平台的 C/C++ 编译工具，以及获取远端源码时的 Git。Windows 使用 Visual Studio C++ Build Tools，Linux 使用基本构建工具，macOS 使用 Xcode Command Line Tools。当前正式构建矩阵提供 Linux x86_64 和 Windows x86_64 下载包；Linux ARM64 和 macOS 等平台可尝试源码构建，macOS 尚未纳入项目验收。

常用参数：

| 参数 | 用途 |
|---|---|
| `--mode auto\|download\|source` | 自动选择、仅下载、仅源码编译 |
| `--version v26Q4.08.AT-D.01` | 选择特定发布版本（默认最新已发布版本） |
| `--source-dir /path/to/Cocktail` | 编译指定本地源码目录 |
| `--archive /path/to/package.tar.gz --sha256 <hash>` | 安装本地制品并校验指定 SHA-256 |
| `--install-dir /path/to/cocktail` | 自定义便携安装根目录 |
| `--system` | Linux 使用 apt/dnf/yum/zypper 安装系统软件包 |
| `--start` | 安装后启动（便携版前台运行，系统版启动服务） |

便携安装默认位于 Linux/macOS 的 `~/.local/opt/cocktail` 或 Windows 的 `%LOCALAPPDATA%\Cocktail`。程序位于 `app/`，数据默认写入同级 `data/`，也可通过 `COCKTAIL_DATA_DIR` 指定。启动 `app/start-cocktail.sh` 或 `app\Start-Cocktail.cmd` 后访问 <http://127.0.0.1:11011>。升级前先停止运行中的 Cocktail，再使用相同安装目录运行安装器，它会替换 `app/` 并保留外部数据。Linux 系统安装使用现有服务和 `/var/lib/cocktail`，详细操作见 [docs/operations.md](docs/operations.md)。

现有手动打包入口仍为 `python3 scripts/package_linux.py` 和 `.\scripts\package-windows.ps1`，MSI 为可选产物，需要 WiX 工具链。

### 首次部署数据库

启动后打开管理端，在数据库步骤选择 PostgreSQL（推荐）、SQLite 或 MySQL。PostgreSQL / MySQL 填写现有专用数据库的连接地址，可选填已同步的只读备库地址。安装向导会检测连接、建立表结构并初始化管理员。数据库主备的晋升及复制由数据库高可用系统负责；晋升后的可写备库会被 Cocktail 自动选用。详见 [数据库部署与主备](docs/operations.md#首次部署数据库与主备切换)。

---

## 文档索引

| 文档 | 内容 |
|:---|:---|
| [docs/README.md](docs/README.md) | 文档索引、阅读路径、维护约定与术语表 |
| [docs/architecture.md](docs/architecture.md) | crate / 进程模型、请求链路、持久化、热接管、Unit/Job 状态机 |
| [docs/operations.md](docs/operations.md) | 部署、环境变量全表、数据目录、备份恢复、升级回滚、排障 |
| [docs/security.md](docs/security.md) | 认证会话、Cookie/CSRF、2FA、限流、加密、RBAC 与 Token 边界 |
| [docs/units.md](docs/units.md) | Unit / Job / Driver 概念、schema 与调用示例、限制 |
| [docs/api.md](docs/api.md) | API 认证头、错误码、端点分组与 WebSocket |
| [docs/development.md](docs/development.md) | 工具链、构建、测试、lint、CI、打包、版本与发布流程 |
| [docs/feature-freeze.md](docs/feature-freeze.md) | AT-D 功能冻结：范围、延期项、允许 / 禁止变更、例外流程、与 AT / BT 冻结关系 |
| [docs/acceptance.md](docs/acceptance.md) | AT-D 验收计划与矩阵、退出标准、已接受限制、Windows / Linux 差异、升级 / 迁移检查 |
| [docs/acceptance-report.md](docs/acceptance-report.md) | AT-D 验收执行结果、缺陷与结论（QA 维护） |
| [docs/releases/26Q4.08.AT-D.01.md](docs/releases/26Q4.08.AT-D.01.md) | 本版本发布说明（变更、已知问题、升级注意、批准行） |
| [admin/README.md](admin/README.md) | 管理端技术栈、脚本、目录结构、页面清单与注意事项 |
| [experimental/README.md](experimental/README.md) | 未接线模块清单与接入约定 |

---

## 架构速览

```
浏览器（React SPA，hash 路由）
  │  HTTP /api/v1/*  +  WS /events/ws、/instances/{id}/logs/ws
  ▼
cocktail-control（Axum + PostgreSQL / SQLite / MySQL）
  │  认证中间件：CSRF + RBAC + 机器 Token + 插件路径白名单
  │  领域模块：scheduler(15s) / reconciler(10s) / ops / plugin_bridge / cluster
  ├─ embedded：cocktail-init 子进程（stdin/stdout JSON-RPC）──► 实例 / 容器 / Unit
  └─ detached（Unix）：cocktail-runtime --serve（Unix socket）──► 持续监督
        └─ 远端：cocktail-agent ──WS /api/v1/agent/ws──► 主控
```

- 启动链路：数据库 → hydrate → 拉起运行时 → 认回运行中实例 → Job 恢复 → 启动调度器/reconciler → 挂载路由与静态站点 → 监听 `COCKTAIL_BIND`（默认 `0.0.0.0:11011`）。
- 主存储由首次部署选定，已有 SQLite 部署继续使用 `data/cocktail.db`。实例、计划任务（含 `next_run` / `enabled`）与 Unit 快照在同一数据库事务内保存；旧版 SQLite 部署首次升级会迁移 `state.json` 中的计划任务。静态站点按 `COCKTAIL_WEB_ROOT` → `./web` → `admin/dist` → exe 同目录解析。

细节见 [docs/architecture.md](docs/architecture.md)。

---

## 安全与边界

| 域 | 实现 |
|:---|:---|
| 密码 | Argon2id（默认参数）+ 随机盐；密码至少 8 字符、字节长度上限 128 |
| 会话 / CSRF | 会话 token = 两个 UUIDv4 simple 拼接，12 天 TTL；HttpOnly + SameSite=Strict Cookie；`COCKTAIL_COOKIE_SECURE=1` 时追加 `Secure`；非机器写请求必须带 `X-Cocktail-CSRF`，CSRF token（一个 UUIDv4 simple）存 localStorage |
| 2FA / 限流 | TOTP（RFC 6238），±1 窗口、恒定时间比较；关闭需密码 + 验证码；已启用时不能直接重新绑定（先关闭再 setup）；同一 IP + 用户名 5 次失败/10 分钟锁定 15 分钟（内存态），另有 5 突发、0.2/s 回填的令牌桶 |
| 随机数 / 加密 | 依赖 CSPRNG（`rand_core::OsRng` / uuid v4 的 getrandom）；自实现 ChaCha20-Poly1305（含 RFC 测试向量，未经第三方审计）；每部署独立 `master.key`，passphrase 模式另有独立 `master.salt` |
| RBAC / Token | 五档角色 + 受限 `plugin` 角色，未知角色回退 `view`；`POST /fleet/bulk` 的 `delete` 额外要求 `settings`（仅 admin / superadmin），其余批量启停要求 `stop`；角色变更在重新登录后生效；`COCKTAIL_API_TOKEN` 命中即 owner 身份并跳过 CSRF，插件 Token 只映射受限 `plugin` 角色与路径白名单 |
| 出站 HTTP | 仅允许 https；拒绝 localhost/私网/metadata；DNS 解析后再校验（防 rebinding）；重定向最多 8 跳且逐跳校验；更新检查与 JRE 下载为已知例外 |
| 审计 / 备份恢复 | 审计双写数据库 `audit_log`（主查询）与 `data/audit.jsonl`（兼容）；恢复先解压到 `.cocktail/tmp` staging，成功后 rename 替换，失败回滚，备份与导出目录分离 |

已知安全边界（不是缺陷修复承诺）：

- 默认监听 `0.0.0.0:11011` 明文 HTTP，非 loopback 仅打印告警；对外部署应设 `COCKTAIL_BIND=127.0.0.1:11011` 并前置 TLS 反代。
- 下载/WS 允许 `?token=`，token 可能进入访问日志或浏览器历史；CSRF token 与权限快照在 localStorage。
- 密钥文件仅 Unix 设 0600，Windows 未做 ACL 加固（未实测）；插件包无签名校验；加密原语为项目自实现，未经第三方审计。

---

## 数据目录

默认根目录 `data/`，可由 `COCKTAIL_DATA_DIR` 改变。

```
data/
  cocktail.db          # SQLite 主存储（选择 SQLite 时）
  database.json / .database.key  # 外部数据库加密连接配置及专用密钥
  state.json           # SQLite 兼容快照，旧版本计划任务迁移来源
  master.key / master.salt   # 加密主密钥；passphrase 模式的每部署独立盐
  .plugin-token / plugin-state.json   # 插件机器 Token（Unix 0600）与启停状态
  runtime.sock / runtime.disabled     # detached manager socket 与 stop-runtime 标记
  instances/<id>/      # 实例工作目录；runtime/jre 为实例独立 JRE
  java/                # 全局 JRE 模板
  logs/                # <id>.console.log、runtime.log、services/
  backups/<instance_id>/   # 本地 zip 备份
  exports/             # 世界导出/下载（与备份隔离）
  units/<safe_id>/     # 通用 Unit 默认 workdir
  tmp/imports/         # 上传/导入临时区
  plugins/ extensions/ runtime/7z/    # 插件、扩展与 7z 缓存目录
```

完整环境变量清单见 [docs/operations.md](docs/operations.md)。

---

## 仓库结构

```
Cocktail/
  crates/cocktail-control   控制面：HTTP/WS API、鉴权、数据库、调度器、静态站点
  crates/cocktail-init      运行时执行器（JSON-RPC 工作进程）与 detached manager
  crates/cocktail-shared    共享类型、协议与运行时工具
  crates/cocktail-unit      Unit/Job 内核：状态机、依赖、驱动抽象；plugin-sdk 插件 SDK
  crates/plugins/           4 个 WASM 插件（watchdog/speclint/gameops/esplus）
  admin/                    React 管理端（Vite + TypeScript）
  dotnet/                   可选 .NET 插件宿主
  packaging/                systemd / env / WiX 打包输入
  scripts/                  deb/rpm/zip/msi 打包、e2e、压测、发布脚本
  experimental/             已实现但未接线的模块（不参与编译）
  design/ docs/             品牌规范与参考文档
```

`cocktail-agent` 的 `[[bin]]` 目标声明在 `crates/cocktail-control/Cargo.toml`，入口为 `src/bin/cocktail-agent.rs`。

---

## 已知限制与已接受风险（AT-D）

以下限制在 AT-D 冻结期间仍然存在，已记录为已接受限制或待验收项；完整清单、退出标准与处置见 [docs/acceptance.md](docs/acceptance.md) 与 [docs/acceptance-report.md](docs/acceptance-report.md)。Windows 已执行范围的最终验收结果为 **33 PASS / 0 FAIL / 24 SKIP**（2026-12-18）；以下限制与 24 个 SKIP 项属于尚未关闭的验证缺口，不代表全部验收项已通过。

- **多节点是半成品**：命令 seq/ack 无持久化、无心跳超时判定、agent 重启后不接管运行中实例；节点离线超过 120s 会把 Starting/Stopping 回收为失败态。
- **数据库 HA 边界**：PostgreSQL / MySQL 支持已同步、晋升为可写状态的备库自动切换；控制面多副本、事务 DAG / Allocator 仍在路线图中。
- **容器路径未实测**：attach stdin、`stop+remove`、workdir 绝对路径、podman 兼容性均未在真实容器回归验证；不作为 AT-D 通过条件，延期至 BT-D。
- **Unit 健康检查有限**：只有 TCP 5s 就绪探针，没有 HTTP/进程级健康检查；重启 attempts 只在进程内（控制面重启清零）。Units / Jobs 管理端为只读控制台，无创建 / 编辑表单（P3b / P7 未做）。
- **备份只支持本地 zip**：S3/WebDAV/内容寻址备份在 `experimental/` 未接线；恢复前自动快照已实现（工作目录不存在时跳过，失败则取消恢复；快照不会覆盖被恢复的备份），实际验证状态见验收报告；导出与下载都落 `data/exports/<instance>/`（随机后缀、24h 清理），与备份隔离；备份 / 恢复 / 删除 / 预览拒绝路径穿越 ID；大文件仍全量内存缓冲。
- **旧版计划任务迁移**：升级前保留 `data/state.json`；首次升级后计划任务与实例快照共同写入所选数据库的事务，SQLite 仍生成兼容快照。
- **调度与 Job**：取消是 best-effort，运行时侧操作可能继续完成；计划任务失败会 60s 重试、连续 5 次自动停用并写审计 / 面板事件，但失败计数与健康状态只在进程内存（重启清零）；`next_run` / `enabled` 只持久化在 `data/state.json`。
- **实例崩溃自动重启**：开启 `auto_restart` 的实例崩溃后固定 2s 重启，无退避与尝试上限（A-15，未复核）；Unit 的指数退避不适用于实例。Windows 启动前磁盘预检走 `df`，会静默失效（A-16，未复核）。
- **审计覆盖未穷举**：主要写操作已覆盖，但没有“每条写路由必审计”的证明。
- **文件与大对象**：上传/下载全量内存缓冲，大文件有 OOM 风险；世界下载读入内存后删除。
- **默认明文监听**：默认 `0.0.0.0:11011`，仅适合本机或受信内网；对外部署应绑定 `127.0.0.1` 并前置 TLS 反代。`?token=` 可能进入日志，Cookie `Secure` 需手动开启。
- **Windows 差异**：Windows 无 detached runtime（embedded 运行时，控制面退出会带走 `cocktail-init` 子进程）；防火墙与踢连接需管理员；IPv6 即时踢连接缺失。进程 Unit 的 Windows 路径问题已修复（有 `unit_driver` 单测与 Windows CI），端到端 Windows process Unit 验收结果见 [docs/acceptance-report.md](docs/acceptance-report.md)。
- **Linux 差异**：本环境只有 Windows，Linux 未做本地验收；Linux 仅有 CI `ubuntu-latest` 单测与工作流覆盖；aarch64 仅打包脚本支持、未实测。detached runtime / systemd 双服务的行为见 [docs/operations.md](docs/operations.md)。
- **JRE 与真实实例**：本环境未做真实 JRE 下载 / `java -version` 校验与真实 Minecraft 启动 / 停止端到端验证；netops 管理员路径与 MSI 安装未验证。
- **升级与迁移**：跨版本 SQLite schema 迁移无显式 migration 框架，反向兼容未验证；升级 / 回滚前必须备份 `data/`（含 `master.key`）。
- **安全边界**：插件包无签名；插件 Token 为宿主级受限 `plugin` 角色，无每插件 scope；Windows 密钥无 ACL 加固；自实现加密未经第三方审计；登录锁定为内存态。
- **前端**：巨型单文件 `App.tsx`、权限快照需重新登录才刷新、部分页面存在未复核的体验问题；视频教程进度为内存态、列表进度恒 0。

---

## 许可证与商标

- 代码以 [Apache License 2.0](LICENSE) 发布；版权与归属声明见 [NOTICE](NOTICE)：Copyright 2026 CocktailMC。
- “Cocktail”“CocktailMC”及 logo 为项目名称与标识；未经许可不得用于暗示官方认可的分发或衍生品牌。
- Minecraft 是 Mojang Studios / Microsoft 的商标与作品；本项目与 Mojang、Microsoft 无隶属或背书关系。
- 徽章来自 [m3 Markdown Badges](https://github.com/ziadOUA/m3-Markdown-Badges)。
