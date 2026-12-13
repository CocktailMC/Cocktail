<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="logo-dark.svg">
    <img src="logo.svg" width="360" alt="Cocktail Manager">
  </picture>
</p>

<h1 align="center">Cocktail Manager</h1>

<p align="center">
  单机多实例的 Minecraft 控制面，兼通用 Unit 平台<br>
  <sub>Developer Preview · 26.4.11-DP · Apache-2.0</sub>
</p>

<p align="center">
  <img src="https://ziadoua.github.io/m3-Markdown-Badges/badges/Rust/rust1.svg" alt="Rust" height="30">
  <img src="https://ziadoua.github.io/m3-Markdown-Badges/badges/React/react1.svg" alt="React" height="30">
  <img src="https://ziadoua.github.io/m3-Markdown-Badges/badges/ViteJS/vitejs1.svg" alt="Vite" height="30">
  <img src="https://ziadoua.github.io/m3-Markdown-Badges/badges/TypeScript/typescript1.svg" alt="TypeScript" height="30">
  <img src="https://ziadoua.github.io/m3-Markdown-Badges/badges/SQLite/sqlite1.svg" alt="SQLite" height="30">
  <img src="https://ziadoua.github.io/m3-Markdown-Badges/badges/Docker/docker1.svg" alt="Docker" height="30">
</p>

Cocktail Manager 是一个自托管的 Minecraft 服务器控制面：Rust 后端管理进程、容器、文件、备份与 JRE，React 管理端提供 Web 界面与实时事件通道，数据保存在本机 SQLite，不依赖外部数据库。

- **控制面 + 管理端**：`cocktail-control`（Axum 0.8 + SQLite）提供 HTTP/WebSocket API、鉴权与静态站点；`admin/` 是 React SPA。
- **单机多实例**：一台机器管理多个实例；控制面重启后热接管仍在运行的进程/容器，不把运行中实例误报为已停止。
- **通用 Unit 平台**：Minecraft 之外的长期服务可以按 `process` / `container` Driver 作为 Unit 管理，动作经 Job 状态机执行。
- **Windows 与 Unix 双形态**：Windows 用 embedded runtime + 命名管道；Unix 默认 detached runtime + systemd 双服务。
- **当前阶段**：Developer Preview，多节点与容器路径仍是半成品，没有 HA；已知限制见下文，不要按生产级高可用产品评估。

版本由发布流水线从 git tag 计算并注入 `Cargo.toml` / `admin/package.json` 与 `/health`；本地工作树版本固定为 `26.4.11-DP`。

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

状态口径：**可用** = 已实现且主路径可用；**有缺陷** = 可用但存在已知语义/边界问题；**仅检测** = 只读能力；**未接线** = 代码在 `experimental/`，不参与编译。未列出的能力不作承诺。

### 实例与运维

| 能力 | 状态 | 说明 |
|:---|:---|:---|
| 实例 CRUD / 启停 / 重启 / 优雅 `stop` / 装核 | 可用 | 删除只移除记录并停止进程，不删数据、备份与计划任务 |
| 控制面热接管 | 可用 | 认回仍在运行的进程/容器；Windows 走命名管道，Unix 由 detached runtime 监督 |
| 控制台 WebSocket + 命令 + 事件中心 | 可用 | 断线自动重连并回填日志；`/events/ws` 推送状态、指标与下载进度 |
| 指标 | 可用 | CPU / 内存 / 玩家数；TPS 依赖核心输出，Vanilla 常取不到 |
| 文件管理 | 可用 | 浏览 / 编辑 / 上传 / 下载 / mkdir；上传下载全量内存缓冲，body 上限 2 GiB |
| 世界与备份 | 有缺陷 | 导出写 `data/exports/`，与备份隔离；世界重置直接删目录、无二次确认；备份为本地 zip，恢复 staging → rename → 回滚，恢复前快照未验证 |
| 计划任务与自动化 | 可用 | 定时备份 / 重启 / 指令；失败按 60s 重试，连续 5 次自动停用并写审计（健康状态仅进程内） |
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
| 更新检查 | 仅检测 | `/update/status` 与资产列表；无自动升级 |
| 视频教程 | 有缺陷 | 进度为内存态，列表进度恒 0 |
| 社区（封禁 / 工单 / 排行榜） | 可用 | 玩家自助门户未实现 |
| JRE 管理 | 可用 | 下载 / 部署 / 缓存命中时 `java -version` 校验 |

**未接线能力**：自定义 RBAC、SSO/OIDC/LDAP、workflow 引擎、内容寻址备份与 S3/WebDAV、Prometheus/告警/诊断、Webhook 重试、OpenAPI 生成、i18n 等代码位于 [`experimental/`](experimental/README.md)，不参与编译，产品中不可用。

---

## 快速开始

### 开发启动

需要 Rust stable 与 Node.js 22+。

```bash
cargo run -p cocktail-control          # 控制面 http://127.0.0.1:11011
cd admin && npm install && npm run dev # 管理端 http://127.0.0.1:5173，代理 /api 与 WS
```

首次打开管理端进入初始化向导，创建最高管理员；之后用该账号登录。本地调试建议显式设置 `COCKTAIL_BIND=127.0.0.1:11011`。

### 生产安装

Linux（deb / rpm）：

```bash
python3 scripts/package_linux.py
sudo dpkg -i dist/cocktail_<version>_amd64.deb
sudo systemctl start cocktail-control
```

Windows（便携 zip）：

```powershell
.\scripts\package-windows.ps1   # 生成 dist\cocktail-<version>-windows-x64.zip，解压后双击 Start-Cocktail.cmd
```

便携包数据在 exe 旁的 `data\`；安装后由 systemd / 启动脚本决定工作目录与 `COCKTAIL_DATA_DIR`。安装路径、升级回滚、日志排查与排障见 [docs/operations.md](docs/operations.md)。MSI 为可选产物，需要 WiX 工具链。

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
| [admin/README.md](admin/README.md) | 管理端技术栈、脚本、目录结构、页面清单与注意事项 |
| [experimental/README.md](experimental/README.md) | 未接线模块清单与接入约定 |

---

## 架构速览

```
浏览器（React SPA，hash 路由）
  │  HTTP /api/v1/*  +  WS /events/ws、/instances/{id}/logs/ws
  ▼
cocktail-control（Axum + SQLite data/cocktail.db）
  │  认证中间件：CSRF + RBAC + 机器 Token + 插件路径白名单
  │  领域模块：scheduler(15s) / reconciler(10s) / ops / plugin_bridge / cluster
  ├─ embedded：cocktail-init 子进程（stdin/stdout JSON-RPC）──► 实例 / 容器 / Unit
  └─ detached（Unix）：cocktail-runtime --serve（Unix socket）──► 持续监督
        └─ 远端：cocktail-agent ──WS /api/v1/agent/ws──► 主控
```

- 启动链路：数据库 → hydrate → 拉起运行时 → 认回运行中实例 → Job 恢复 → 启动调度器/reconciler → 挂载路由与静态站点 → 监听 `COCKTAIL_BIND`（默认 `0.0.0.0:11011`）。
- 默认数据库 `data/cocktail.db`（SQLite，20 张表）；`data/state.json` 只是兼容快照，启动时 SQLite 优先、JSON 仅用于迁移；静态站点按 `COCKTAIL_WEB_ROOT` → `./web` → `admin/dist` → exe 同目录解析。

细节见 [docs/architecture.md](docs/architecture.md)。

---

## 安全与边界

| 域 | 实现 |
|:---|:---|
| 密码 | Argon2id（默认参数）+ 随机盐；密码至少 8 字符、字节长度上限 128 |
| 会话 / CSRF | 会话 token = 两个 UUIDv4 simple 拼接，12 天 TTL；HttpOnly + SameSite=Strict Cookie；`COCKTAIL_COOKIE_SECURE=1` 时追加 `Secure`；非机器写请求必须带 `X-Cocktail-CSRF`，CSRF token（一个 UUIDv4 simple）存 localStorage |
| 2FA / 限流 | TOTP（RFC 6238），±1 窗口、恒定时间比较，关闭需密码 + 验证码；同一 IP + 用户名 5 次失败/10 分钟锁定 15 分钟（内存态），另有 5 突发、0.2/s 回填的令牌桶 |
| 随机数 / 加密 | 依赖 CSPRNG（`rand_core::OsRng` / uuid v4 的 getrandom）；自实现 ChaCha20-Poly1305（含 RFC 测试向量，未经第三方审计）；每部署独立 `master.key`，passphrase 模式另有独立 `master.salt` |
| RBAC / Token | 五档角色 + 受限 `plugin` 角色，未知角色回退 `view`；角色变更在重新登录后生效；`COCKTAIL_API_TOKEN` 命中即 owner 身份并跳过 CSRF，插件 Token 只映射受限 `plugin` 角色与路径白名单 |
| 出站 HTTP | 仅允许 https；拒绝 localhost/私网/metadata；DNS 解析后再校验（防 rebinding）；重定向最多 8 跳且逐跳校验；更新检查与 JRE 下载为已知例外 |
| 审计 / 备份恢复 | 审计双写 SQLite `audit_log`（主查询）与 `data/audit.jsonl`（兼容）；恢复先解压到 `.cocktail/tmp` staging，成功后 rename 替换，失败回滚，备份与导出目录分离 |

已知安全边界（不是缺陷修复承诺）：

- 默认监听 `0.0.0.0:11011` 明文 HTTP，非 loopback 仅打印告警；对外部署应设 `COCKTAIL_BIND=127.0.0.1:11011` 并前置 TLS 反代。
- 下载/WS 允许 `?token=`，token 可能进入访问日志或浏览器历史；CSRF token 与权限快照在 localStorage。
- 密钥文件仅 Unix 设 0600，Windows 未做 ACL 加固（未实测）；插件包无签名校验；加密原语为项目自实现，未经第三方审计。

---

## 数据目录

默认根目录 `data/`，可由 `COCKTAIL_DATA_DIR` 改变。

```
data/
  cocktail.db          # SQLite 主存储：管理员/会话/实例/units/jobs/audit 等 20 张表；audit.jsonl 为双写审计文件
  state.json           # 兼容快照（SQLite 优先，仅迁移用）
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
  crates/cocktail-control   控制面：HTTP/WS API、鉴权、SQLite、调度器、静态站点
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

## 已知限制（Developer Preview）

- **多节点是半成品**：命令 seq/ack 无持久化、无心跳超时判定、agent 重启后不接管运行中实例；节点离线超过 120s 会把 Starting/Stopping 回收为失败态。
- **无 HA**：SQLite 单文件存储，多副本 / 事务 DAG / Allocator 仍在路线图中。
- **容器路径未实测**：attach stdin、`stop+remove`、workdir 绝对路径、podman 兼容性均未在真实容器回归验证。
- **Unit 健康检查有限**：只有 TCP 就绪探针，没有 HTTP/进程级健康检查；重启计数只在进程内。
- **备份只支持本地 zip**：S3/WebDAV/内容寻址备份在 `experimental/` 未接线；“恢复前自动快照”未验证。
- **调度与 Job**：取消是 best-effort，运行时侧操作可能继续完成；计划任务失败会 60s 重试、连续 5 次自动停用并写审计，但失败历史只在进程内存（重启清零）。
- **审计覆盖未穷举**：主要写操作已覆盖，但没有“每条写路由必审计”的证明。
- **文件与大对象**：上传/下载全量内存缓冲，大文件有 OOM 风险。
- **默认明文监听**：默认 `0.0.0.0:11011`，仅适合本机或受信内网。
- **Windows 差异**：Windows 无 detached runtime；防火墙与踢连接需管理员；进程 Unit 的 Windows 路径问题已修复（有 `unit_driver` 单测，Windows CI 跑 `cargo test -p cocktail-control`），但无端到端 Windows Unit 启动断言。
- **前端**：巨型单文件 `App.tsx`、权限快照需重新登录才刷新、部分页面存在未复核的体验问题。

---

## 许可证与商标

- 代码以 [Apache License 2.0](LICENSE) 发布；版权与归属声明见 [NOTICE](NOTICE)：Copyright 2026 CocktailMC。
- “Cocktail”“CocktailMC”及 logo 为项目名称与标识；未经许可不得用于暗示官方认可的分发或衍生品牌。
- Minecraft 是 Mojang Studios / Microsoft 的商标与作品；本项目与 Mojang、Microsoft 无隶属或背书关系。
- 徽章来自 [m3 Markdown Badges](https://github.com/ziadOUA/m3-Markdown-Badges)。
