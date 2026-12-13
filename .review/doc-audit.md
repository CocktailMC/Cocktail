# Cocktail 文档事实审计（唯一事实来源）

> **审计对象**：`D:\Cocktail` 当前工作树（含未提交改动）。
> **审计快照时间**：2026-12-13 21:14 (+08:00)。
> **审计方法**：只读静态核查（grep/read + `git status`），未运行 `cargo build/test`、未实测 Docker/安装包；已有评审 `.review/*` 作为交叉证据并抽样复核。
> **⚠ 并发变更警告**：审计期间其他成员正在改文档与代码 —— README 行数由 239 → 262 变化，`项目方案.md` 观测到 844/684 两种行数，`experimental/` 由 `src/` 移出死代码的改动正在落地。**行号是快照值，引用前请以最终文件重新定位**；结论以本文件 B–H 章的代码证据为准。
> **证据约定**：`路径:行号` 均指审计快照时的工作树；"未验证"= 静态可见但未运行/未实测；"experimental"= 位于 `experimental/`、不参与编译。

---

## A. 文档现状清单

| 文档 | 定位 | 快照状态 | 过时程度 | 建议处理 |
|---|---|---|---|---|
| `README.md` | 对外门面：功能总览、安全、环境变量、数据布局、安装包 | 262 行；`git status` 显示 M（审计期间被并发重写）。已新增"运维加固（2026-12）""已知限制"两节 | **中**：安全段已大致对齐代码；但环境变量表仍缺 8+ 项、数据布局仍是旧模型、"备份恢复 snapshot 校验"描述的是已移出编译的模块 | 基于本审计 §E/§F/§G/§I 再校一轮；删除/改写 §I 列的 7 处 |
| `项目方案.md` | 产品线/商业化/路线图长文（v1.0 草案，2026-09-12） | 844 行（HEAD 版本）；未被 `git status` 标记修改 | **高**：§1 现状评估多处与代码相反（"无 RBAC""单一 super-admin"）；§5 roadmap 的 P1/P2/P3a 早已落地，P4 "简易 RBAC" 已被五档 RBAC 超越 | 标"历史战略文档，不代表当前实现"或重写 §1/§5；只保留商业化/治理部分 |
| `admin/README.md` | 管理端说明 | 32 行 **Vite 官方模板原文**，无任何 Cocktail 信息 | **高（无效文档）** | 重写：dev/build/lint 脚本、代理配置、页面清单、权限快照机制 |
| `experimental/README.md` | 未接线模块清单与约定 | 34 行，10 个模块 + 约定 | **准确**（与当前代码一致：`lib.rs:1-37` 已无这些 mod，`src/` 已无对应文件，副本在 `experimental/`） | 保留；补一句"清单中的能力不得写入 README 功能表" |
| `design/webui/brand-spec.md` | WebUI 品牌规范 | 35 行，核验日期 2026-09-13 | 低（与 `logo.png` 语义一致，未逐像素复核） | 保留，随 logo 方案定稿同步 |
| `design/edge-scroll/brand-spec.md` | Edge/Scroll 发行轨品牌规范 | 42 行，核验日期 2026-09-12 | 低 | 保留，注意"徽章体系"等商业内容不在代码中 |
| `.trae/documents/cocktail-init-split.md` | init 拆分设计（control/init 边界、secrets 拆双端、IPC） | 实现已落地（P2） | 低-中：设计仍成立，个别细节（README 所述 fallback）已演进 | 标"设计文档（已实现）"；不作为能力声明 |
| `.trae/documents/cocktail-system-rfc.md` | Unit/Job/Allocation RFC（Draft v0.5） | P1/P2/P2.5 已落地，P3a 部分落地 | 中：Allocation/Scheduler 仍是设想，PD 前不得引用为现状 | 标"RFC/路线图，非现状" |
| `.trae/documents/cocktail-orchestration-roadmap.md` | P3a→P7 编排路线 | 头部写 "Draft v0.2（P3a 已落地）" | 中：其 §1 盘点已被当前代码超越（Unit UI、健康检查、重启退避、Job deadline 均已补） | 更新 P3a 完成度；P7 表单/依赖图仍未做 |
| `.trae/documents/refactor-handlers-dbpool-tests.md` | handlers 拆分/r2d2/集成测试 | 已落地（`api/handlers/` 目录 + `db.rs` DB pool） | 低 | 标"已完成" |
| `.review/成熟度评审报告.md` + 4 份 area | 74 条成熟度发现 | **已部分过期**：D-01/D-02/D-03/D-05 后死代码处置、C-01/C-02/C-03/C-04、B-01/B-02/B-04/B-05/B-08/B-12、A-02/A-03/A-05/A-19 等已在当前工作树修复 | 中 | 文档作者可当"设计动机"，**不能再当现状**；本审计 §C/§G 已标注哪些已修 |

---

## B. 事实基线（组件 / 进程 / 启动 / 状态机 / 持久化）

### B.0 组件关系（当前工作树）

```
                 浏览器（admin/ React SPA，hash 路由）
                    │  HTTP /api/v1/*  +  WS /events/ws、/instances/{id}/logs/ws
                    │  认证：HttpOnly Cookie cocktail_token / Bearer / ?token(下载·WS)
                    ▼
┌──────────────────────────────────────────────────────────────────────┐
│ cocktail-control（Axum 0.8 + SQLite data/cocktail.db）              │
│  auth 中间件(CSRF+RBAC+机器Token+插件白名单) → handlers → 领域模块    │
│  scheduler(15s) / reconciler(10s) / ops / plugin_bridge / cluster    │
└───────┬──────────────────────────────┬───────────────────────────────┘
        │ embedded: stdin/stdout JSON-RPC │ detached(Unix): Unix socket
        ▼                                  ▼
┌───────────────────────┐          ┌──────────────────────────────────┐
│ cocktail-init（子进程）│          │ cocktail-runtime --serve（manager）│
│  实例进程/容器/文件/   │          │  监督实例与 Unit，control 重启不退出│
│  JRE/备份/世界/7z      │          └──────────────────────────────────┘
└───────┬───────────────┘
        │ spawn / docker|podman API / named pipe(Windows)
        ▼
   Minecraft Java 进程 / 容器 / 通用 Unit 进程
        │
        └─(远端)──► cocktail-agent ──WS /api/v1/agent/ws──► 主控
```

### B.1 组件与二进制

| 组件 | 产物 | 入口 | 职责 | 证据 |
|---|---|---|---|---|
| 控制面 | `cocktail-control` | `crates/cocktail-control/src/main.rs:1-40` | Axum HTTP+WS API、鉴权、SQLite、调度器/reconciler、静态站点托管 | `lib.rs:1-37`、`lib.rs:578-631` |
| 节点 Agent | `cocktail-agent` | `src/bin/cocktail-agent.rs:1-4` | 连主控 `/api/v1/agent/ws`，执行远端 Apply/Stop/Command | `agent_runtime.rs`、`Cargo.toml` [[bin]] |
| 运行时执行器 | `cocktail-init` | `crates/cocktail-init/src/main.rs` | stdin/stdout JSON-RPC 2.0 工作进程：实例进程/文件/JRE/备份/容器 | `main.rs:1-34`、`rpc.rs:449-746` |
| 独立运行时管理器 | `cocktail-runtime` | `crates/cocktail-init/src/bin/cocktail-runtime.rs` | `--serve <socket>`：Unix domain socket 上的 detached manager，监督 Unit/实例 | `runtime_host.rs:1-11,238-311`、`serve.rs:60-82` |
| 插件 SDK | crate `cocktail-plugin-sdk` | `crates/cocktail-plugin-sdk/src/lib.rs` | 插件开发接口 | Cargo workspace 成员 |
| WASM 插件 | 4 个 `cdylib` | `crates/plugins/{watchdog,speclint,gameops,esplus}` | 事件订阅/规格校验/游戏运营/经济 | `Cargo.toml` 成员；`checks.yml:34-49` 构建 wasm32 |
| 管理端 | 静态站点（Vite） | `admin/`，路由 `App.tsx`/`hashRoute.ts` | 36+ 页面/面板、WS 实时通道 | `admin/src/*` |
| .NET 插件宿主（可选） | `dotnet/Cocktail.PluginHost` | 外部进程 | gRPC/HTTP 插件宿主，由 `COCKTAIL_PLUGIN_HOST` 指定 | `plugin_bridge.rs:88-98` |

### B.2 进程/运行时模型（两种部署形态 + Agent）

1. **embedded（默认 Windows；Unix 可强制）**：control 以子进程 + stdin/stdout JSON-RPC 拉起 `cocktail-init`（`lib.rs:74-120`、`init_client.rs`）；Windows 上 detached 直接被禁用（`runtime_host.rs:45-55`、`cocktail-init/src/serve.rs:75-82`）。
2. **detached（默认 Unix）**：control 连接 `$XDG_RUNTIME_DIR/cocktail/runtime-<deployment>.sock`，不存在则拉起 `cocktail-runtime --serve`；control 退出不杀 manager，manager 崩溃由新 control 通过 pid/workdir 接管；断线 3s 重连循环（`runtime_host.rs:1-11,107-164,313-364`）。
3. **多节点**：Agent 连 `/api/v1/agent/ws`（`cluster.rs`、`agent_runtime.rs:30-45`），协议 `PROTOCOL_VERSION`（`cocktail-shared/src/proto.rs`）；现状为心跳 + 命令下发，断线 seq/ack 重放、agent 重启 adopt 未实现（README 已知限制 §248 与评审 B-11/B-18 一致，**本轮未复核是否补**）。
4. **热接管**：`instance::reattach_running`（`lib.rs:566`）在启动时认回仍在跑的进程/容器；Windows 走命名管道继续写控制台（README:222；实现 `--stdin-bridge`，`main.rs:6-12`）。

### B.3 启动链路（`run_plane`，`lib.rs:560-634`）

```
main → run_plane
  → DB pool（data/cocktail.db，db.rs:8,38）
  → hydrate：SQLite 优先；state.json 仅兼容迁移（state.rs:372-404）
  → units::sync_snapshot（instances→units 投影，units.rs:162-405；B-17 双主数据仍存在）
  → runtime_host::start（detached）或 supervisor 拉起 init（embedded，lib.rs:74-79）
  → instance::reattach_running → jobs::recover
  → spawn_scheduler(15s) / spawn_reconciler(10s) / ops::spawn（state.rs:243-263）
  → plugin_bridge::spawn_event_forwarder / maybe_autostart（lib.rs:575-576）
  → Router + auth 中间件 + CORS + 安全头 + Trace（lib.rs:578-598,663-673）
  → resolve_web_root（COCKTAIL_WEB_ROOT → ./web → admin/dist → exe 同目录，lib.rs:637-661）
  → bind COCKTAIL_BIND 默认 0.0.0.0:11011（lib.rs:613-616），非 loopback 仅 warn（lib.rs:617-623）
```

### B.4 Unit / Job / Driver 状态机与语义（当前工作树）

- **JobState 13 态**：queued/blocked/ready/leased/dispatched/running/cancelling/succeeded/failed/timed_out/cancelled/unknown/superseded；合法迁移表见 `crates/cocktail-unit/src/state.rs:12-99`；embedded 执行器允许 queued→running 捷径（`state.rs:5-9,168-171`）。
- **deadline/取消**：`COCKTAIL_JOB_TIMEOUT_SECS` 默认 1800s（`jobs.rs:39-47`）；运行中 cancel 为 best-effort（`jobs.rs:49-60`），控制面重启后 running→Unknown（`jobs.rs` recover）。
- **Driver**：`process`（command/args/port/stop_mode/grace_secs）与 `container`（docker/podman/image/container_port）。schema 由 `unit-drivers` 返回（`unit_driver.rs:1400-1460`）。
- **停止语义**：默认 `graceful`，超 `grace_secs`（默认 30，1–3600）后补发 force（`unit_driver.rs:41-127,344-365,796-850`）。
- **启动语义**：先端口预检 `ensure_port_free`（`unit_driver.rs:308-340,573-580`），有 port 时做 TCP readiness 探针（最多 5s，200ms 间隔，`unit_driver.rs:321-342,607-625`）；未就绪不写 healthy。
- **自动重启**：reconcile 按 `UnitSpec.restart.policy` 指数退避（2/4/8…上限 60s，`unit_driver.rs:408-460,877-1010`）；attempts 仅进程内，控制面重启清零（README:249 已声明）。
- **Unit 日志**：`GET /api/v1/system/units/{id}/logs`，读 `data/logs/<safe_id>.console.log`（`unit_driver.rs:1385-1400`；路由 `api/mod.rs:35-38`）。
- **容器 Unit**：容器名 `cocktail-unit-<id前12>`（`cocktail-shared/src/runtime.rs:8-20`）；`stop_mode/grace_secs` 目前只作为控制面预算，运行时仍 `stop+remove`（README:249；`unit_driver.rs:833-850`）。
- **已知边界（当前树仍存在）**：desired=active 的创建/PUT 不触发启动（B-15，未复核修复）；units 表仍是 instances 的只读投影（B-17）；容器 Unit 默认 workdir 相对路径问题（B-10，未实测）。

### B.5 插件宿主与扩展

- WASM（Extism）默认进程内，host 标识默认 `wasm://in-process`（`plugin_bridge.rs:88-98`）；可选 .NET 宿主地址由 `COCKTAIL_PLUGIN_HOST` 覆盖。
- 插件目录：`COCKTAIL_PLUGIN_DIR`（默认 `data/plugins`，`plugin_bridge.rs:647`）、`data/extensions`（`plugin_bridge.rs:652`）、状态 `data/plugin-state.json`（`:664`）。
- 运行期 reload：`POST /api/v1/extensions/reload`、`PUT /api/v1/extensions/{id}`（`api/mod.rs:353-361`）；插件 UI/API 代理 `any /api/v1/ext/{plugin_id}/{*rest}`（`api/mod.rs:362-369`）。
- 插件事件：默认只转发状态类事件，`COCKTAIL_PLUGIN_EVENTS=all|1` 才含日志/指标/下载进度（`plugin_bridge.rs:141-160`）。
- 插件 Token 语义：**受限 `plugin` 角色** + 路径白名单（仅 `/instances*`、`/nodes` 只读、`/events` 只读、`/tutorials`、`/health`），见 `lib.rs:919-1055`、`auth.rs:245-274`。`COCKTAIL_API_TOKEN` 才是 owner 级机器 Token。

### B.6 持久化

- **SQLite** `data/cocktail.db`（`db.rs:8`）为**主存储**：20 张表（`db.rs:105-350`）：panel_settings、admins、sessions、login_attempts、nodes、instances、netops_rules、player_profiles、global_bans、tickets、player_actions、audit_log、automations、jobs、job_deps、job_events、resource_locks、units、unit_state、unit_instances。
- **`data/state.json`**：兼容快照；每次 persist 仍写（`state.rs:265-288`），但启动时 SQLite 优先、JSON 仅用于迁移（`state.rs:372-404`）。README "state.json # 实例与计划任务" 已不是主存储。
- **审计**：`util::audit` 双写 `data/audit.jsonl` + SQLite `audit_log`（`util.rs:387-419`）；`list_audit` 优先 SQLite（`util.rs:279-299`）；启动时把旧 jsonl 迁入 SQLite 并改名 `.migrated`（`util.rs:226-262`）。
- **密钥**：`data/master.key`、passphrase 模式 `data/master.salt`（`secrets.rs:6-7,55-112`）；Unix 0600，Windows 无 ACL 处理（D-18，仍存在）。
- **插件 Token**：`data/.plugin-token`（`plugin_bridge.rs:100-119`），Unix 0600、Windows 无 ACL。

---

## C. 功能矩阵（能力 | 后端 | API | UI | 成熟度 | 证据）

状态口径：**可用** = 已实现且主路径可用；**有缺陷** = 可用但已知语义/边界问题；**仅后端** = 无 UI 入口；**未接线/experimental** = 不参与编译；**未验证** = 静态可见未实测。

| 能力 | 后端 | API | UI 入口 | 成熟度/已知限制 | 证据 |
|---|---|---|---|---|---|
| 实例 CRUD/启停/重启 | ✅ | `/instances*` | 实例页/创建页 | 可用；删除仅移除记录+停止，不删数据/备份/计划（A-13） | `api/mod.rs:96-118`；`instance/registry.rs` |
| 实例热线重新接管 | ✅ | — | 自动 | 可用（pid/容器/命名管道） | `lib.rs:566`；README:222 |
| 控制台 WS + 命令 | ✅ | `/instances/{id}/command`、`/logs/ws` | 控制台 tab | 可用；Docker 已改 attach stdin（本轮改动），`write_stdin_exec` 仍作回退 | `process.rs:567,877,946`、`runtime.rs:458-546` |
| 控制台日志 REST/回填 | ✅ | `/instances/{id}/logs` | 断线回填 | 可用（C-03 已修） | `api/mod.rs:120`；`useLiveSocket.ts` |
| 指标 CPU/内存/TPS/玩家 | ✅ | `/instances/{id}/metrics` | 仪表盘 | **有缺陷**：TPS 依赖注入 `tps` 命令+英文正则，Vanilla 常为 None（A-10）；侧栏假 sparkline 已移除（C-12 已修，本轮未逐行复核） | `instance/metrics.rs`、`runtime_util.rs:79-107` |
| 装核（Paper/Vanilla 等） | ✅ | `/cores/*`、`/instances/{id}/install` | 版本/导入 tab | 可用 | `api/mod.rs:184-195`、`instance/versions.rs` |
| 插件/Mod 仓库 | ✅ | `/modrinth/*`、`/hangar/*`、`/spiget/*` + install | 插件商店 | 可用；Spiget 图标代理前端未用 | `api/mod.rs:196-226`、`instance/modrinth.rs` 等 |
| `server.properties` 表单 | ✅ | `GET/PUT /instances/{id}/properties` | 服务端配置 tab | 有缺陷：全量重写丢注释；运行中改端口会漂移（A-12）；已补审计（`registry.rs:1303`） | `util.rs:86-113`、`registry.rs:1303-1319` |
| 文件浏览/编辑/上传/下载/删除/mkdir | ✅ | `/instances/{id}/files*` | 文件 tab | 可用；上传/下载全内存缓冲（A-20），body 上限 **2 GiB** | `api/mod.rs:8,125-147`、`handlers/files.rs:84-98` |
| 世界列表/重置/导入导出/上传下载 | ✅ | `/instances/{id}/worlds*` | 世界 tab | 有缺陷：重置直接 `remove_dir_all`、无确认/备份（A-02 修复未覆盖重置） | `instance/worlds.rs:55-65` |
| 备份创建/删除/恢复/预览 | ✅ | `/instances/{id}/backups*` | 备份 tab | 修复中：导出改存 `data/exports/`（A-02）、恢复临时目录+rename+回滚（A-03）；恢复前自动快照**未逐行复核** | `registry.rs:2929-2960`、`cocktail-init/src/files.rs:860-880` |
| 实例克隆/预检/版本比对 | ✅ | `/clone`、`/preflight`、`/version-compare`、`/version-rescan` | 控制 tab | 有缺陷：运行中克隆不一致、跨节点克隆只落本地（A-14）；Windows 磁盘预检用 `df` 失效（A-16） | `api/mod.rs:284-296`、`registry.rs:2028-2074` |
| 玩家列表/详情/kick/ban/op/白名单/RCON | ✅ | `/instances/{id}/players*`、`/rcon/*` | 玩家 tab | 有缺陷：玩家名路径参数未白名单校验，可注入换行（A-11）；高风险操作已补确认（C-11 部分） | `api/mod.rs:227-258`、`lib.rs:784-819` |
| 计划任务（备份/重启/指令） | ✅ | `/schedules` | 计划任务 tab | 有缺陷：失败吞错仍推进 next_run、远端实例任务必失败无人知（A-04）；已补审计（`registry.rs:2060`） | `registry.rs:1908-1963` |
| 自动化（规则） | ✅ | `/automations` | 自动化 tab | 可用；动作是自由文本 `restart,notify_qq,start:<uuid>`（C-16） | `automations.rs`、`api/mod.rs:317-324` |
| 网络/防火墙/netops | ✅ | `/network`、`/netops*` | 全局网络 | 可用；Windows 需管理员；IPv6 即时踢连接缺失 | `netops.rs`、`handlers/network.rs` |
| 机群汇总/批量操作 | ✅ | `/fleet/summary`、`/fleet/bulk` | 机群总览 | 可用；批量删无确认（C-01 已补 confirmDanger，未逐项复核） | `api/mod.rs:306,333` |
| 多节点管理 | ✅ | `/nodes*`、`/agent/ws` | 节点/Agent | 有缺陷：seq/ack 无持久化、心跳无超时、agent 重启不 adopt（B-11/B-18，未复核修复）；远端 Starting/Stopping 120s 回收已实现 | `cluster.rs`、`registry.rs:1111-1197` |
| 用户与角色（五档） | ✅ | `/users*` | 用户权限 | 可用；`admin` 无 `users/nodes.manage/2fa.manage`，`support` 无 `netops.write`、`developer` 无 `players*` | `auth.rs:173-319` |
| 2FA（TOTP） | ✅ | `/auth/2fa/*` | 账号/TwoFactorPanel | 可用；关闭需密码+验证码（D-02 已修）；±1 窗口、`ct_eq` 恒定时间 | `totp.rs:36-46`、`handlers/auth.rs:558-630,795-900` |
| 会话/Cookie/CSRF | ✅ | `/auth/login|logout|me|password`、`/setup` | 登录/初始化 | 可用：HttpOnly+SameSite=Strict Cookie，Secure 需环境变量；CSRF token 仍存 localStorage | `handlers/auth.rs:91-122`、`admin/src/api.ts:542-578` |
| 审计日志 | ✅ | `/audit` | 审计日志 | 覆盖大幅提升（实例/Unit/世界/用户等），但未做"全写路由穷举"验证；双写 jsonl+SQLite | `util.rs:226-299,387-419`、`system.rs` 10 处、`registry.rs` 40 处 |
| 全局事件/WS 推送 | ✅ | `/events`、`/events/ws` | 事件中心 | 可用；前端重连已实现（`useLiveSocket.ts`） | `api/mod.rs:316,341` |
| 通用 Unit CRUD/启停/action | ✅ | `/system/units*` | **Units / Job 页（新增）** | 可用；无 Drive 表单/依赖图（P7） | `api/mod.rs:13-56`、`admin/src/UnitsPage.tsx` |
| Job 列表/详情/取消 | ✅ | `/system/jobs*` | Units/Job 页 jobs pane | 可用只读+取消；无时间线图（P7） | `api/mod.rs:51-56` |
| Unit 模板/Driver schema | ✅ | `/system/unit-templates`、`/unit-drivers` | Units 页展示 | 可用 | `api/mod.rs:17-24`、`unit_driver.rs:1400-1460` |
| 进程 Driver | ✅ | 同上 | Units 页创建（未复核是否支持表单） | 可用（Windows 路径已安全化）；停止默认优雅 | `unit_driver.rs:254,344-365` |
| 容器 Driver | ✅ | 同上 | Units 页 | 有缺陷：workdir 需绝对路径、stop_mode 仅控制面预算、容器日志采集仍无 | `unit_driver.rs:833-850`、README:249 |
| 扩展中心（WASM/.NET） | ✅ | `/extensions*`、`/ext/{id}/*` | 扩展中心 | 可用；插件表单渲染类型有限（C-10） | `plugin_bridge.rs`、`ExtensionsPage.tsx` |
| 社区：封禁/工单/申诉 | ✅ | `/bans`、`/tickets`、`/player-actions`、`/leaderboard`、`/profiles/{name}` | 封禁与工单/排行榜 | 有缺陷：玩家自助门户无路由（D-15） | `handlers/community.rs`、`community.rs` |
| 视频教程 | ✅ | `/tutorials`、`/tutorials/mine`、`/{id}/progress` | 视频教程 | 有缺陷：列表进度恒 0、进度内存存储、`COCKTAIL_TUTORIALS` 可覆盖目录（C-05 部分修复未复核） | `handlers/tutorial_api.rs:41-97` |
| 更新检查 | ✅ | `/update/status`、`/update/assets` | 关于页/更新面板 | 仅检测；无自动升级（C-18） | `handlers/release.rs`、`release_check.rs` |
| 关于页/版本徽章/字标 | — | `/health`、`/settings`、`/fleet/summary` | 关于 Cocktail 页 | 新增（未提交）；失败静默默认"—" | `admin/src/AboutPage.tsx`、`VersionBadge.tsx`、`Wordmark.tsx` |
| SSO/OIDC/LDAP | ❌ experimental | — | — | 未接线 | `experimental/identity.rs` |
| 自定义 RBAC/API Key | ❌ experimental | — | — | 未接线（实际是 auth.rs 五档） | `experimental/rbac.rs` |
| 内容寻址备份/S3/WebDAV | ❌ experimental | — | — | 未接线；真实备份是 init zip | `experimental/{backup,storage}.rs` |
| Prometheus/告警/诊断 | ❌ experimental | — | — | 未接线；无 `/metrics` | `experimental/{metrics,diagnostics}.rs` |
| Webhook 重试/恢复码 | ❌ experimental | — | — | 真实崩溃 Webhook 是单次 POST best-effort（A-17） | `experimental/ops_extra.rs`、`util.rs:422-438` |
| OpenAPI 文档 | ❌ experimental | — | — | 未注册路由、约 20 端点不存在（D-14） | `experimental/openapi.rs` |
| i18n | ❌ experimental | — | — | handlers 硬编码中文 | `experimental/i18n.rs` |
| workflow 引擎 | ❌ experimental | — | — | 未接线 | `experimental/workflow.rs` |

---

## D. API 端点清单（以 `crates/cocktail-control/src/api/mod.rs` 快照为准）

> 认证：`Authorization: Bearer <token>` 或 HttpOnly Cookie `cocktail_token`；下载/WS 额外允许 `?token=`（仅 GET + `/files/download`、`/worlds/download`、`/backups/download`、`/logs/ws`、`/events/ws`，`lib.rs:1100-1107`）。
> 写请求（非 GET/HEAD/OPTIONS）必须带 `X-Cocktail-CSRF`（机器 Token 豁免，`lib.rs:984-997`）。
> 错误码：`401 未授权`、`403 CSRF/权限/需初始化`、`404`、`409/400`、`429 限流`、`503 db_unavailable`（`lib.rs:857-1010`）。

### D.1 公开（无鉴权，`lib.rs:844-855`）

| 方法 | 路径 | 说明 |
|---|---|---|
| GET | `/api/v1/health` | 健康/版本/平台/插件宿主状态 |
| POST | `/api/v1/setup` | 初始化最高管理员 |
| POST | `/api/v1/auth/login` | 登录 |
| GET/POST | `/api/v1/agent/ws` | Agent 通道（自带 Token） |
| GET | `/api/v1/update/status` | 更新检查 |
| GET | `/api/v1/update/assets` | 发布资产 |
| GET | `/api/v1/tutorials` | 教程目录 |

### D.2 鉴权/账号

| 方法 | 路径 | 权限词 | 说明 |
|---|---|---|---|
| GET | `/auth/me` | view | 当前用户+权限+过期时间 |
| POST | `/auth/logout` | view | 清会话 |
| PUT | `/auth/password` | view | 改密（校验旧密码） |
| POST | `/auth/2fa/setup|verify|disable` | 2fa.manage | 2FA 管理（disable 需密码+TOTP） |
| GET | `/auth/2fa/status` | view | 2FA 状态 |

### D.3 实例域（`/api/v1/instances*`，`required_perm` 见 `lib.rs:745-827`）

| 方法 | 路径 | 权限词 |
|---|---|---|
| GET/POST | `/instances` | view / **instances.manage** |
| GET/PUT/DELETE | `/instances/{id}` | view / instances.manage / settings |
| POST | `/{id}/start` | start |
| POST | `/{id}/stop`、`/{id}/restart` | stop |
| POST | `/{id}/command` | console |
| POST | `/{id}/eula` | settings |
| GET | `/{id}/logs` | view |
| GET | `/{id}/metrics` | view |
| GET | `/{id}/files`、`/files/content`(GET)、`/files/download` | files.read |
| PUT/DELETE | `/files/content`、`/files/upload`、`/files/mkdir`、`/import-archive`、`/install-jar`、`/startup-jar` | files.write / plugins |
| POST | `/{id}/install`（装核） | plugins（读 view） |
| GET/POST | `/{id}/backups`；DELETE `/{backups_id}`；POST `/{id}/restore`；GET `/{id}/preview` | backups.read / backups |
| GET/PUT | `/{id}/properties` | view / settings |
| GET | `/{id}/plugins`；POST `/{name}/enable|disable` | plugins.read / plugins |
| GET | `/cores/{core}/versions`、`/{version}/loaders` | view |
| 仓库 | `/modrinth/*`、`/hangar/*`、`/spiget/*`、`/{id}/*/install` | view / plugins |
| GET | `/{id}/players`、`/players/history`、`/players/{name}/detail` | view / players / players.detail |
| POST | `/{id}/players/{name}/{action}` | players.kick / players.ban / players.pardon / players.op / players.deop / players.whitelist / rcon |
| POST | `/{id}/players/{name}/rcon` | rcon |
| POST/GET | `/{id}/rcon/exec|status|setup` | rcon / rcon.setup |
| GET/POST | `/{id}/worlds`、`/{world}/reset|export|import|upload`、`/{world}/download` | backups.read / backups |
| POST | `/{id}/clone` | settings |
| GET | `/{id}/preflight`、`/{id}/version-compare`；POST `/{id}/version-rescan` | view / settings |
| GET/PUT | `/{id}/spec` | view / **instances.manage**（apply-spec） |
| GET/POST | `/schedules`；DELETE `/schedules/{id}` | view / automations |
| GET | `/fleet/summary`；POST `/fleet/bulk` | view / stop |

### D.4 通用 Unit / Job（`/api/v1/system*`，`lib.rs:677-692`）

| 方法 | 路径 | 权限词 |
|---|---|---|
| GET/POST | `/system/units` | view / settings |
| GET/PUT/DELETE | `/system/units/{id}` | view / settings |
| GET | `/system/units/{id}/actions`、`/{id}/logs` | view |
| POST | `/system/units/{id}/actions/{action}` | settings |
| POST | `/system/units/{id}/activate` | start |
| POST | `/system/units/{id}/deactivate` | stop |
| GET | `/system/unit-templates`、`/system/unit-drivers` | view |
| GET | `/system/jobs`、`/system/jobs/{id}` | view |
| POST | `/system/jobs/{id}/cancel` | settings（`lib.rs:689-692`） |

### D.5 平台/运维/生态

| 方法 | 路径 | 权限词 | 说明 |
|---|---|---|---|
| GET/PUT | `/settings` | view / settings | 面板设置 |
| GET | `/audit` | view | 审计（过滤 action/instance/actor/q/limit/offset） |
| GET/POST/DELETE/PUT | `/users`、`/users/{id}` | users | 用户管理（superadmin 全量） |
| GET/POST/DELETE | `/nodes`、`/nodes/{id}` | nodes / nodes.manage | 节点 |
| GET | `/network`；GET/POST/DELETE | `/netops`、`/netops/kick|resync` | netops.view / netops.write |
| GET/POST/DELETE | `/automations`、`/automations/{id}` | view / automations |
| GET/POST/DELETE | `/bans`、`/bans/{id}` | players / players.ban / players.pardon |
| GET/POST | `/tickets`、`/{id}/claim|approve|reject` | players |
| GET | `/player-actions`、`/leaderboard`、`/profiles/{name}` | players |
| GET | `/tutorials/mine`、POST `/{id}/progress` | view | 教程进度（内存） |
| POST | `/qqbot/test` | settings | QQ 通知测试（单向） |
| GET | `/events` | view | 面板事件 |
| GET | `/docker/status|images`；POST `/images/pull` | view / settings |
| GET | `/java`；POST `/install|ensure`；DELETE `/java/{id}` | view / settings |
| GET/POST/PUT | `/extensions`、`/reload`、`/{id}` | view / settings |
| ANY | `/ext/{plugin_id}`、`/ext/{plugin_id}/{*rest}` | 插件代理（view/settings） |
| GET | `/fleet/summary` | view |

### D.6 WebSocket

| 路径 | 用途 | 鉴权 |
|---|---|---|
| `/api/v1/events/ws` | 面板/实例事件流（状态、指标、下载进度、日志） | Cookie / Bearer / `?token=`（GET） |
| `/api/v1/instances/{id}/logs/ws` | 单实例控制台日志流 | 同上（`?token=` 允许） |
| `/api/v1/agent/ws` | 节点 Agent 协议 | 公开路由 + 节点 Token 协商 |

### D.7 路由统计与遗漏核对

- `api/mod.rs` 共 **128 条 `.route(...)` 定义、128 个 `/api/v1/` 路径字面量**；因链式 `.get().post()` 叠加，实际"方法+路径"组合约 **150+**（`api/mod.rs:12-369`）。
- 公开路由 7 条（`lib.rs:844-855`）；其余全部经 `auth_middleware`（`lib.rs:838-1026`）。
- 无路由但代码里出现过的路径（文档不得写）：`/api/v1/openapi.json`、`/ready`、`/metrics`、`/i18n/*`、`/workflows`、`/storage`、`/roles`、`/grants`、`/apikeys`、`/alerts` —— 这些只存在于 `experimental/openapi.rs`（未注册，D-14）。
- 文件下载白名单里仍有 `/backups/download` 分支但**无对应路由**（`lib.rs:1104`），属死分支。
- 前端 `admin/src/api.ts` 与真实路由逐条对照**未发现调用不存在的端点**（评审 C 区 §3.2 结论，本轮抽查抽样一致）。

---

## E. 环境变量全表（逐项以代码为准）

| 变量 | 默认 | 作用 | 代码位置 |
|---|---|---|---|
| `COCKTAIL_BIND` | `0.0.0.0:11011` | 控制面监听地址；非 loopback 仅 warn | `lib.rs:613-623`、`state.rs:93-96` |
| `COCKTAIL_API_TOKEN` | 空（不启用） | owner 级机器 Token；绕过 CSRF、等同超管 | `state.rs:97-99`、`lib.rs:923-947` |
| `COCKTAIL_WEBHOOK_URL` | 空 | 全局崩溃 Webhook（面板设置可覆盖） | `state.rs:100-102,144-152` |
| `COCKTAIL_WEB_ROOT` | 无；回退 `./web`→`admin/dist`→exe 同目录 | Admin 静态目录 | `lib.rs:637-661` |
| `COCKTAIL_CORS_ORIGINS` | 追加本机 `127.0.0.1/localhost:5173,11011` | 额外 CORS 来源（逗号分隔） | `lib.rs:1074-1098` |
| `COCKTAIL_PROXY` | 无；Windows 读系统代理 | 强制 HTTP 代理 | `http.rs:115`、`cocktail-init/src/http.rs:104` |
| `HTTPS_PROXY` / `HTTP_PROXY` | 系统环境 | 标准代理变量（reqwest 原生） | 标准库行为；未逐行复核 |
| `COCKTAIL_MASTER_KEY` | 无 → `data/master.key` → 随机生成 | 32 字节 hex 或 passphrase | `secrets.rs:55-112` |
| `COCKTAIL_PLANE` | `http://127.0.0.1:11011` | Agent 连主控基地址 | `agent_runtime.rs:30-33` |
| `COCKTAIL_NODE_TOKEN` | 必填（Agent） | 节点 Token | `agent_runtime.rs:34-36` |
| `COCKTAIL_PLUGIN_HOST` | `wasm://in-process` | 插件宿主地址 | `plugin_bridge.rs:88-98` |
| `COCKTAIL_PLUGIN_TOKEN` | 生成 `data/.plugin-token` | 插件机器 Token（受限 `plugin` 角色） | `plugin_bridge.rs:100-119`、`lib.rs:948-982` |
| `COCKTAIL_PLUGIN_DIR` | `data/plugins` | 插件目录 | `plugin_bridge.rs:647` |
| `COCKTAIL_PLUGIN_AUTOSTART` | `1` | 是否自启动插件宿主 | `plugin_bridge.rs:168-172` |
| `COCKTAIL_PLUGIN_EVENTS` | 空（仅状态类事件） | `all`/`1` 转发日志/指标/下载事件 | `plugin_bridge.rs:141-143` |
| `COCKTAIL_COOKIE_SECURE` | 空（不加 Secure） | 会话 Cookie 追加 `Secure` | `handlers/auth.rs:83-102` |
| `COCKTAIL_JOBS` | 开启 | `0/false/off/no` 关闭 Job 日志回退直执行 | `jobs.rs:30-37` |
| `COCKTAIL_JOB_TIMEOUT_SECS` | `1800` | 单 Job 执行预算（秒） | `jobs.rs:39-47` |
| `COCKTAIL_RUNTIME_SOCKET` | `$XDG_RUNTIME_DIR/cocktail/runtime-<deployment>.sock` → `data/runtime.sock` | detached manager socket | `runtime_host.rs:62-84` |
| `COCKTAIL_RUNTIME_PATH` | exe 同目录/PATH/`cocktail-init` | `cocktail-runtime` 二进制路径 | `runtime_host.rs:238-268` |
| `COCKTAIL_RUNTIME_EMBEDDED` | 未设（Unix 默认 detached） | `1` 强制 embedded | `runtime_host.rs:45-55` |
| `COCKTAIL_RUNTIME_DISABLED` | 未设 | `1` 禁用 detached（README 未列） | `runtime_host.rs:49` |
| `COCKTAIL_DATA_DIR` | `data` | 数据根/实例目录/运行时隔离键（**README 缺**） | `instance/files.rs:12-37`、`runtime_host.rs:92` |
| `COCKTAIL_INIT_PATH` | exe 同目录/PATH | `cocktail-init` 二进制路径（**README 缺**） | `init_client.rs:291-293`、`lib.rs:190-201` |
| `COCKTAIL_TUTORIALS` | 内置目录 | 教程目录 JSON 文件路径（**README 缺**） | `handlers/tutorial_api.rs:46-55` |
| `XDG_RUNTIME_DIR` | 无 → `data/runtime.sock` | detached socket 目录（**README 缺**） | `runtime_host.rs:69-83` |
| `DOCKER_HOST` | 系统默认 | 容器引擎地址（**README 缺**） | `cocktail-init/src/runtime.rs:642` |
| `PATH` | 系统 | 查找 `cocktail-init`/`cocktail-runtime`/`java` | `init_client.rs:293-311`、`java.rs:92` |
| `HOSTNAME` | 空 | Agent 节点名回退（**README 缺**） | `agent_runtime.rs:394` |
| `RUST_LOG` | 无 | tracing 过滤（运维用；README 缺） | `lib.rs:60`、各 main |

> 结论：README 变量表**缺 8 项**（COCKTAIL_DATA_DIR、COCKTAIL_INIT_PATH、COCKTAIL_JOB_TIMEOUT_SECS、COCKTAIL_TUTORIALS、COCKTAIL_PLUGIN_EVENTS、COCKTAIL_RUNTIME_DISABLED、XDG_RUNTIME_DIR、DOCKER_HOST），且 `COCKTAIL_PLUGIN_TOKEN` 描述错误（不是"宿主与控制面之间的认证 Token"这句本身错，但漏了"它同时是插件机器 Token、对应受限 plugin 角色"这层语义）。

---

## F. 数据与文件布局（当前代码事实）

```
<工作目录>/                      # 安装包下由 systemd/env 指定 cwd 与 COCKTAIL_DATA_DIR
data/
  cocktail.db                  # SQLite 主存储：admins/sessions/instances/units/jobs/audit/... (db.rs:8,105-350)
  state.json                   # 兼容快照（SQLite 优先；仅迁移用） (state.rs:33,265-288,372-404)
  master.key                   # 加密主密钥，首次启动随机生成 (secrets.rs:6)
  master.salt                  # passphrase 模式每部署独立盐 (secrets.rs:7)
  audit.jsonl                  # 审计追加文件（与 SQLite 双写） (util.rs:397-419)
  audit.jsonl.migrated         # 旧 jsonl 迁入 SQLite 后的改名 (util.rs:226-262)
  .plugin-token                # 插件机器 Token（Unix 0600） (plugin_bridge.rs:106-118)
  plugin-state.json            # 插件启停状态 (plugin_bridge.rs:664)
  runtime.sock                 # detached manager socket（XDG 不可用时） (runtime_host.rs:83)
  runtime.disabled             # stop-runtime 标记，阻止自动重拉 (runtime_host.rs:366-368)
  instances/<id>/              # 实例工作目录（可被 COCKTAIL_DATA_DIR 改根）(instance/files.rs:17-37)
    runtime/jre/               # 实例独立 JRE（java.rs 部署；meta+java -version 校验）
    .cocktail/tmp/             # 备份/恢复临时区（恢复原子替换用）(cocktail-init/src/files.rs:245,860-880)
  java/                        # 全局 JRE 模板 (cocktail-init/src/java.rs:33)
  java/temurin-NN-jre/
  logs/                        # 控制台/服务/运行时日志
    <id>.console.log           # 实例控制台日志 (process.rs:384,766-770)
    runtime.log                # detached manager 日志 (runtime_host.rs:277-283)
    services/                  # supervisor 托管服务日志 (supervisor.rs:376)
  backups/<instance_id>/       # zip 备份（仅备份）(cocktail-init/src/files.rs:281,419)
  exports/                     # 世界导出/下载（与备份隔离，A-02 修复）(registry.rs:2929-2960)
  units/<safe_id>/             # 通用 Unit 默认 workdir (unit_driver.rs:254)
  tmp/imports/                 # 上传/导入临时区 (handlers/files.rs:187)
  plugins/                     # WASM/.NET 插件目录（COCKTAIL_PLUGIN_DIR）(plugin_bridge.rs:647)
  extensions/                  # 扩展目录 (plugin_bridge.rs:652)
  runtime/7z/                  # 7z 运行时缓存 (cocktail-init/src/sevenz.rs:17)
```

> README 数据布局偏差：未列 `.plugin-token`、`plugin-state.json`、`runtime.sock`、`runtime.disabled`、`exports/`、`units/`、`tmp/`、`extensions/`、`runtime/7z/`、`logs/runtime.log`、`audit.jsonl.migrated`；`cocktail.db` 注释过窄；`state.json` 注释错误（非主存储）。

---

## G. 安全事实表（README 现声称 vs 实际 vs 建议表述）

| README 声称（快照行号） | 实际代码 | 判定 | 建议表述 |
|---|---|---|---|
| 密码 Argon2id + 随机盐；8–128 字符（:135） | `argon2::Argon2::default()` + `SaltString::generate(OsRng)`；`chars().count()<8`、`len()>128`（注意 8 是字符、128 是字节）(auth.rs:123-163) | **真（有细节）** | "Argon2id（默认参数）+ 随机盐；密码至少 8 字符、字节长度上限 128" |
| 会话 UUID 拼接 token，12 天 TTL；写请求强制 CSRF 头（:136） | `Uuid::new_v4().simple()`×2；`SESSION_TTL_HOURS=12*24`；非机器写请求校验 `x-cocktail-csrf`（auth.rs:14,165-167；lib.rs:984-997） | **真** | 保留；补"CSRF token 存 localStorage（非 HttpOnly）" |
| 2FA TOTP RFC6238，±1 窗口，恒定时间比较（:137） | `for drift in -1..=1`；`crypto::ct_eq`（totp.rs:36-46） | **真** | 保留 |
| 限流：同 IP+用户名 5 次/10 分钟；不信任 XFF（:138） | 内存失败表 key=`{peer}|{username}`，5 次/600s→锁 900s（auth.rs:15-17,64-84；handlers/auth.rs:195-196）；另有令牌桶 5 容量/0.2s 回填（state.rs:129-131） | **部分真** | "登录失败 5 次/10 分钟锁定 15 分钟（内存态，重启清零）；另有 5 突发、0.2/s 回填的令牌桶；对端 IP 取自 ConnectInfo" |
| 凭据：Set-Cookie HttpOnly; SameSite=Strict；Write 校验 CSRF（:139） | `session_cookie()`：HttpOnly、SameSite=Strict、Max-Age=12d；Secure 仅 `COCKTAIL_COOKIE_SECURE=1`（handlers/auth.rs:91-122）；setup/login/change_password 下发 | **真** | 保留 |
| 浏览器端不再持久化 token；脚本仍可用 JSON token Bearer（:140） | `memoryToken` 仅内存；localStorage 存 CSRF/权限/过期/登录标记；旧 token 键被清除（admin/src/api.ts:542-594） | **真（会话 token）** | 保留，别称"端上无凭据"（CSRF/权限仍落 localStorage） |
| 随机数源全部 rand_core::OsRng（:141） | `crypto::random_bytes` 用 OsRng；但 **session token 用 `uuid::Uuid::new_v4()`**（uuid crate 的 getrandom），非 rand_core::OsRng 调用（auth.rs:165-166） | **部分真** | "全部依赖 CSPRNG（rand_core::OsRng / uuid v4 getrandom），无自实现 PRNG 回退" |
| 加密 ChaCha20-Poly1305；每部署 master.key + 独立 salt（:142） | **自实现** ChaCha20（20 轮）/Poly1305/HKDF/SHA256（crypto.rs:1-440，带 RFC 向量测试）；master.key 随机生成；master.salt 仅 passphrase 模式生成（secrets.rs:55-67） | **真但需限定** | "自实现 ChaCha20-Poly1305（含 RFC 测试向量，未经第三方审计）；主密钥每部署独立；passphrase 模式另有独立 salt" |
| RBAC 五档，未知角色回退仅 view（:143） | `permissions()` 五档+`plugin` 特殊角色；`can()` superadmin 直通；未知角色 `vec!["view"]`（auth.rs:173-329） | **真（有缺口）** | 补"`admin` 不含用户/nodes.manage/2FA 管理；角色变更在下一次登录后生效（前端权限快照来自登录响应）" |
| 备份恢复 snapshot 路径双重校验（:144） | 该描述对应 **`experimental/backup.rs` 的 vault**（已移出编译，见 experimental/README:19）；真实恢复是 `cocktail-init/src/files.rs` 的 zip 解压（临时 staging → rename → 失败回滚，files.rs:483-544,860-880） | **假/失效** | 删除该条；改为"恢复先解压到 `.cocktail/tmp` staging，成功后 rename 替换，失败回滚；备份与导出目录分离" |
| JRE 缓存命中时 `java -version` 探测，meta 不符重新部署（:145） | `ensure_instance_jre` 读 `.cocktail.json` meta 后用 `java -version` 校验 actual major，不一致视为失效；复制后再次校验（cocktail-init/src/java.rs:415-444,496-515） | **真** | 保留 |
| 审计：写操作落 `data/audit.jsonl`，可按操作者过滤（:146） | 双写 jsonl + SQLite `audit_log`（util.rs:387-419）；`list_audit` 优先 SQLite 并支持 action/instance/actor/q（util.rs:266-299）；覆盖已扩展（registry.rs 40 处、system.rs 10 处），但**未做全路由穷举**；旧 jsonl 启动时迁移（util.rs:226-262） | **部分真** | "审计双写 SQLite audit_log（主查询）与 data/audit.jsonl（兼容）；可在审计页按操作者/动作/实例/关键字过滤；覆盖实例/Unit/世界/用户等主要写操作" |
| `COCKTAIL_API_TOKEN` 等同超管、等价关闭 2FA（:153、:253） | 命中后取 `superadmin` 角色、CSRF 跳过（lib.rs:923-947,984） | **真** | 保留（并强调仅可信机器） |
| `COCKTAIL_PLUGIN_TOKEN` 为".NET 宿主与控制面认证 Token"（:163） | 它同时是**控制面接受的插件机器 Token**：角色 `plugin` + 路径白名单（lib.rs:948-982,1034-1055）；默认宿主是 wasm 进程内 | **部分真** | "插件机器 Token（也是 .NET 宿主调用控制面的凭据）；对应受限 plugin 角色，仅可访问 /instances*、/nodes(只读)、/events(只读)、/tutorials、/health" |

其他安全事实（README 未声称）：
- **默认监听 0.0.0.0:11011 明文**（lib.rs:613-623）；非 loopback 只 warn，不改默认（D-07 仍存在）。
- **query token 白名单**允许下载/WS 用 `?token=`，token 可能进日志/历史（D-08 仍存在；`lib.rs:1100-1107`）。
- **密钥文件权限仅 Unix 0600**；Windows 无 ACL（secrets.rs:82-90、plugin_bridge.rs:121-135）。
- **插件 Token 仍可读实例文件/env**；插件包无签名（README:253 已承认）。
- **登录失败表内存态**（重启清零、多实例不共享）；容量淘汰已改为不误清锁定项（auth.rs:93-121）。
- **CORS** 默认本机 4 个来源 + `COCKTAIL_CORS_ORIGINS` 追加，`allow_credentials(true)`（lib.rs:578-598,1074-1098）。
- **安全响应头**由 `hardening::security_headers()` 统一注入（lib.rs:1057-1072）。

---

## H. 构建 / 测试 / CI / 打包（标注实测状态）

### H.1 本机开发与构建

| 命令 | 说明 | 实测状态 |
|---|---|---|
| `cargo run -p cocktail-control` | 默认跑控制面（default-run，`crates/cocktail-control/Cargo.toml`） | 未实测（审计为只读） |
| `cargo build --release -p cocktail-control -p cocktail-init --bins` | CI 用（`e2e-verify.yml:28-29`） | 未实测 |
| `cargo build --target wasm32-unknown-unknown -p cocktail-plugin-{watchdog,speclint,gameops,esplus}` | WASM 插件（`checks.yml:43-49`、`scripts/build-wasm-plugins.ps1`） | 未实测 |
| `cd admin && npm install && npm run dev` | Vite dev server 5173，代理 `/api`（`vite.config.ts`，未逐行复核代理目标） | 未实测 |
| `cd admin && npm ci && npm run build` | `tsc -b && vite build`（`package.json:9`） | 未实测 |
| `cd admin && npm run lint` | `oxlint`（`package.json:10`） | 未实测 |
| `cargo fmt --all -- --check` / `cargo clippy -p cocktail-control ...` | CI（`checks.yml:16-21`） | 未实测 |

### H.2 测试

| 类型 | 命令/位置 | 实测 |
|---|---|---|
| Rust 单测 | `cargo test -p cocktail-control -p cocktail-init -p cocktail-shared -p cocktail-unit`（Linux + **Windows** 两个 job，`checks.yml:20-32`） | 未运行；评审称"280 tests green"（README 旧稿/评审口径），**未复验** |
| E2E | `bash scripts/e2e_verify.sh` + `bash scripts/rbac_matrix.sh`（Linux，`e2e-verify.yml:37-41`） | 未运行 |
| 压力 | `scripts/stress.ps1`、`scripts/stress2.ps1`（Windows，`stress-windows.yml`） | 未运行 |
| 安装冒烟 | `install-smoke.yml`：构建 deb→断言 payload 含 control/init/runtime+web→systemd 双 unit→健康/安全头/setup→密钥 0600→purge | 未运行 |
| 发布脚本测试 | `scripts/release/test_cocktail_release.py`（pytest，未在 CI 中看到显式调用） | 未运行 |

### H.3 CI workflows（`on` 触发与内容）

| 文件 | 触发 | 内容 |
|---|---|---|
| `ci.yml` | PR / manual | 调 `checks.yml` |
| `checks.yml` | `workflow_call` | rustfmt/clippy/test（ubuntu）；**Windows tests**（windows-latest，本轮新增）；wasm 构建；admin lint+build |
| `dt-release.yml` | push main / manual（confirm=release） | plan→注入版本→Linux deb/rpm/tar.gz→Windows zip→GitHub Release+校验和 |
| `package-linux.yml` | manual | deb/rpm/stage tar.gz artifact |
| `install-smoke.yml` | PR（packaging/control/init/Cargo 变更）/ manual | DEB 构建+安装+健康+权限断言 |
| `e2e-verify.yml` | manual / push main、feat/** | 构建→e2e_verify.sh→rbac_matrix.sh |
| `stress-windows.yml` | manual / push stress/**、feat/** | Windows 压测+内存峰值告警（>1200MB 失败） |
| `windows-smoke.yml` | 未读全文（本轮未复核触发条件） | 构建 zip + health 探活（评审 D-16 描述） |

### H.4 打包与版本来源

- **Linux**：`python3 scripts/package_linux.py`（deb/rpm；缺 nfpm 自动下载）；payload `packaging/nfpm.yaml`、systemd `cocktail-control.service` + `cocktail-runtime.service`、env `/etc/cocktail/cocktail.env`；安装冒烟断言三二进制与 web 存在（`install-smoke.yml:38-66`）。
- **Windows**：`scripts/package-windows.ps1` 生成 zip（便携包 `data\`）；`scripts/package-windows-msi.ps1` + `packaging/windows/Cocktail.wxs`（WiX v3，CI 视为 optional，`rules.toml [assets]`）。
- **版本单一来源**：`Cargo.toml:17` workspace `version = "26.4.11-DP"`；`admin/package.json:4` 同值；`scripts/release/cocktail_release.py` 从 git tag（`vYYQn.MAJOR.STAGE.MINOR[+BUILD]`，`scripts/release/rules.toml`）规划版本，并在发布时用 `set-version` 写回 Cargo.toml + package.json（`cocktail_release.py:576-605`）；`/health` 把 semver 展示为 `26Q4.11.DP`（`handlers/health.rs:9-45`）。
- 判定：README:9 "版本由 git tag 自动驱动" **方向正确**（发布流水线从 tag 计算版本），但**本地工作树版本是固定的 `26.4.11-DP`，不会自动跟随 tag**；建议表述为"发布流水线由 git tag 驱动，构建时注入 Cargo.toml/package.json 与 /health"。

---

## I. README 逐条核对（快照 262 行；行号可能因并发改写偏移）

| 行号 | 原文/要点 | 问题 | 建议替换 |
|---|---|---|---|
| 9 | "版本由 git tag 自动驱动" | 只对发布流水线成立；本地版本固定 | "版本由发布流水线从 git tag 计算并注入（Cargo.toml / package.json / /health）" |
| 25 | "实例可热接管：控制面重启后…不会误显示成已停止" | 真，但未说平台/模式差异 | 补"Windows 走命名管道；Unix 可 detached runtime 保监督" |
| 34/41 | "CPU、内存、TPS、在线人数" + "审计日志落 SQLite" | TPS 对 Vanilla 常为 None（A-10）；内部两处审计表述不一致（:41 SQLite vs :146 jsonl） | 统一审计表述；TPS 标"依赖核心输出，Vanilla 可能不可用" |
| 38 | "文件浏览与 512 MiB 上传" | **实际 body 上限 2 GiB**（`api/mod.rs:8`），且全量读内存（A-20） | "文件浏览与上传（body 上限 2 GiB；大文件当前全量缓冲，注意内存）" |
| 43 | 多节点"已具备基础能力…seq/ack、远端网络监控尚未实现" | 基本准确；agent 重启 adopt 也未实现（B-18） | 补"agent 重启后不能接管运行中实例" |
| 93 | Unit"健康检查（TCP 就绪探针）与基础自动重启（指数退避、最多 5 次）已接入…process 停止默认优雅" | **与代码一致**（unit_driver.rs:321-460,796-850）；"最多 5 次"来自 spec 默认（默认尝试数需按 UnitSpec.restart 确认） | 保留；补"attempts 仅进程内，重启清零" |
| 97 | "容器实例命令通道改为 attach stdin，不再 docker exec" | 主路径已 attach（`process.rs:567`、`runtime.rs:488-546`），但 `write_stdin_exec` 仍存在为回退（`runtime.rs:431`、`process.rs:946`），**未实测容器** | "主路径改为 attach stdin；无 attach 时回退 docker exec（未在真实容器回归验证）" |
| 98 | "恢复改为临时目录原子替换 + 恢复前自动快照 + 失败回滚" | 原子替换+回滚已见（`cocktail-init/src/files.rs:531-538`）；"恢复前自动快照"**未逐行复核** | 复核后保留或缺省该半句 |
| 101 | "管理端：新增 Units/Job 只读控制台、危险操作二次确认、WS 断线重连与日志回填、移除假指标" | UnitsPage/confirmDanger(10 处)/useLiveSocket 均在；"移除假指标"（InstanceRail）本轮未复核 | 保留，删去未复核细节或标注"（部分）" |
| 124 | "管理员：…网络、节点；无用户管理" | 管理员有 `nodes`（只读）但**无 `nodes.manage`**；有 netops.write；无 2fa/users/settings? 有 settings | "管理员：实例/控制台/文件/插件/玩家/备份/网络(读写)/节点(只读)，无用户、无节点增删、无 2FA 管理" |
| 129 | "同一用户名连续 5 次登录失败锁定 15 分钟" | 实际键是 **IP+用户名**，且另有令牌桶 | "同一 IP+用户名 5 次失败/10 分钟锁定 15 分钟（内存态）" |
| 137 | 2FA "±1 窗口" | 真 | 保留 |
| 138 | 限流"5 次/10 分钟" | 漏令牌桶；"不信任 XFF"真 | 见 §G 建议 |
| 144 | 备份恢复 snapshot 路径双重校验 | **描述已移出编译的 experimental/backup.rs** | 删除，改为实际 zip 恢复语义（§G） |
| 146 | 审计落 `audit.jsonl` | 与 :41 矛盾；SQLite 为主 | 见 §G 建议 |
| 150-170 | 环境变量表 | 缺 8 项（§E）；`COCKTAIL_PLUGIN_TOKEN` 语义不全；`COCKTAIL_RUNTIME_EMBEDDED` 未提 `COCKTAIL_RUNTIME_DISABLED` | 用 §E 全表替换 |
| 174-186 | 数据目录 | `state.json` 非主存储；缺 exports/units/tmp/plugin-state/.plugin-token/socket/logs/runtime/7z 等 | 用 §F 替换 |
| 194 | "Unix 安装包会同时安装 cocktail-runtime.service…cocktail-control stop-runtime" | 真（`main.rs:19-29`、`packaging/systemd/`、`install-smoke.yml:91-98`） | 保留 |
| 219-222 | Windows 便携/MSI 数据路径、管理员运行防火墙 | 基本可信；MSI 路径/实际产物未验证 | 标注"MSI 为可选产物" |
| 235-242 | 仓库结构 | 缺 `crates/cocktail-shared`、`crates/cocktail-init`、`crates/plugins`、`crates/cocktail-plugin-sdk`、`experimental/`（已有）、`dotnet/`、`design/` | 补全 |
| 248-254 | 已知限制 | 大体准确；"节点离线 120s 回收"真（`registry.rs:1111-1174`）；"Unit workdir 建议绝对路径"真（B-10） | 保留，补"detached runtime 仅 Unix" |

**README 缺失的 UI 能力（本轮新增但正文未提）**：Units/Job 只读控制台（导航"Units / Job"）、关于页（AboutPage）、版本徽章（VersionBadge）、字标（Wordmark）、更新检查面板、事件中心、用户权限、节点/Agent、教程、社区/排行；以及"角色变更需重新登录才更新权限快照"这一产品行为（C-13）。

**README 缺失的平台矩阵**：Windows = embedded runtime（detached 禁用）、Windows 网络功能需管理员、Unix = detached runtime + systemd 双服务、容器需要 Docker/Podman、Windows process Unit 曾 100% 失败（已修但无回归测试证据）。建议单列一小节。

---

## J. 项目方案.md 过时断言清单（行号基于 HEAD 844 行版本；该文件审计期间行数有波动）

| 行号 | 原文 | 实际（当前工作树） | 处理 |
|---|---|---|---|
| 5 | "基于 Cocktail Manager v0.1 (26Q3) 源码评估" | 当前版本 `26.4.11-DP`（26Q4，`Cargo.toml:17`） | 更新基线 |
| 12 | 执行摘要"缺 RBAC、无 HA" | RBAC 五档已实现（`auth.rs:173-329`）；HA 仍无（SQLite 单文件） | 改为"有基础 RBAC，无 HA" |
| 31 | "多节点 Agent ⚠ 半成品（心跳无网络监控）" | Agent 有心跳/指标转发（`cluster.rs`、`state.rs:17-29` NodeLive），但无 seq/ack 持久化（B-11）；"无网络监控"可能已不准确 | 复核后改写 |
| 33 | "备份 ⚠ 仅本地 zip（无 S3/SFTP）" | 仍仅本地 zip；S3/WebDAV 在 `experimental/storage.rs` 未接线 | 保留并注明"experimental" |
| 34 | "认证 ⚠ 单一 super-admin" | **已过期**：五档角色 + plugin 受限角色 + 2FA + 机器 Token 分离 | 重写 |
| 35 | "多租户/HA ❌ 无（SQLite 单文件）" | 正确 | 保留 |
| 36 | "可观测性 ⚠ 固定阈值（无 Prometheus/Syslog）" | 正确；Prometheus 在 `experimental/metrics.rs` | 保留并注明 |
| 37 | "IPv6 即时踢连接 ❌ 缺失（winnet.rs:340）" | 正确（Windows 仅 IPv4 SetTcpEntry；IPv6 靠防火墙规则，README:222） | 保留 |
| 48-53 | 主要短板："agent 无 seq/ack""无 RBAC""备份仅 zip""IPv6 缺失" | 除"无 RBAC"外仍成立（见 B.4/B.2） | 删除"无 RBAC" |
| 65 | main 分支"无版本号,无发布物" | 仓库有 Cargo 版本与发布流水线（`dt-release.yml`） | 与现状矛盾，属战略描述，需标"目标状态" |
| 247-252 | P4 "简易 RBAC"、P5 "备份多目标" | P4 已被现有五档 RBAC 超越；P5 未做（experimental） | 更新阶段状态 |
| 560-609 | Phase 1–5 时间线（2026 Q4 起） | 当前 2026-12，P1/P2/P3a 已落地，P4/P5/P6/P7 见 roadmap | 标"历史路线，已完成项见 .trae roadmap" |
| 44 | "声明式 reconcile 协议…扩展到分布式不需重设计" | 部分成立；远端 reconcile 仍有缺口（A-05 已修 120s 回收，其余未复核） | 收敛措辞 |

> 另：`项目方案.md` 的"现有能力 ✅ 完整"表（26-33 行）对实例/装核/控制台/网络给出"完整"评价，与本审计 §C 的"有缺陷"项（备份恢复、调度、玩家注入、TPS）冲突，建议降级为"基础可用，存在已知缺陷（见 .review/doc-audit.md §C）"。

---

## K. 术语表与统一译名

| 术语 | 统一中文 | 定义（当前实现语义） | 避免 |
|---|---|---|---|
| Instance | 实例 | Minecraft 服务器实例，主数据在 `instances` 表；工作目录 `data/instances/<id>` | 服务器（歧义：MC 进程/整机） |
| Unit | Unit（保留英文） | 通用被管对象（Minecraft 实例投影或 process/container 服务），`units` 表；P3a 中仍是 instances 投影 | 单元（生硬）/服务（易混） |
| Job | Job（保留英文） | 一次动作的执行记录与状态机（13 态），`jobs` 表 | 任务（与"计划任务"混淆） |
| Driver | 驱动（首现）→ Driver | 执行器类型：`process` / `container` | 驱动（无上下文时） |
| Schedule | 计划任务 | 定时执行 backup/restart/command 的持久化条目 | 调度器（指 scheduler 内部循环） |
| Runtime | 运行时 | 两种含义需分开：**运行时管理器**=`cocktail-runtime`（detached manager）；**实例 JRE**=`data/instances/<id>/runtime/jre` | 一律写"runtime"（歧义） |
| Control plane | 控制面 | `cocktail-control` 进程/二进制 | 主控、服务端 |
| Admin UI | 管理端 | `admin/` React 站点 | 前端、面板（"面板"另指 panel settings） |
| Node / Agent | 节点 / Agent | 远端节点用 `cocktail-agent` 连主控；本机节点 id=`local` | 代理（proxy 歧义） |
| Panel settings | 面板设置 | `panel_settings` 表（名称/webhook/QQ 等） | 控制台设置 |
| Reattach / adopt | 热接管 / 认回 | 控制面重启后重新接管运行中的进程/容器 | 恢复（与备份恢复混） |
| Preflight | 预检 | 启动前端口/磁盘/EULA 检查 | 检查（泛） |
| Readiness | 就绪探针 | TCP connect 成功即就绪（Unit） | 健康检查（泛称） |
| desired / observed | 期望状态 / 观测状态 | units.desired vs unit_state | 期望值 |
| Overlay / export | 导出（世界） | `data/exports/`，非备份 | 备份 |
| experimental | 未接线模块 | 不参与编译，见 `experimental/README.md` | 实验特性（暗示可用） |
| Developer Preview | 开发预览 | 版本阶段 DP；无稳定性承诺 | 内测版 |

---

## L. 未验证 / 存疑项（明确标注，禁止在文档中当事实写）

1. **容器路径全部未实测**：attach stdin 写入、`stop+remove`、workdir 绝对路径、podman 兼容性（本机无 Docker/Podman）。
2. **恢复前自动快照**是否存在：只确认 staging→rename→失败回滚（`cocktail-init/src/files.rs:483-544,860-880`），未确认恢复前是否调用 create_snapshot。
3. **上传/下载是否已流式化**：`handlers/files.rs:84-98`、`handlers/worlds.rs:47-55` 仍见 `field.bytes()`/整体读入（A-20 未修）。
4. **BUG/评审已修项是否真正生效**：B-15（desired=active 不启动）、B-17（units 投影）、B-18（agent adopt）、C-12（假 sparkline）、C-13（权限快照刷新）仅抽样，未逐条复核。
5. **审计覆盖率**：只确认 `util::audit` 调用点数量增加（registry 40/system 10），未做"每条写路由必审计"的穷举断言。
6. **Windows 密钥 ACL**：代码仅 `#[cfg(unix)]` 设 0600（`secrets.rs:82-90`、`plugin_bridge.rs:121-135`），Windows 行为未实测。
7. **CI 实际绿/红**：未运行；`checks.yml` 的 Windows job 为本轮新增，是否稳定未知。
8. **MSI 产物**：`scripts/package-windows-msi.ps1` 与 `packaging/windows/Cocktail.wxs` 未逐行读，实际文件名/安装路径未验证（README:220-228）。
9. **安装路径** `/etc/cocktail/cocktail.env`、`/var/lib/cocktail`：来自 nfpm/systemd/env 文件，未逐行核对（`packaging/nfpm.yaml`、`packaging/env/cocktail.env`）。
10. **`COCKTAIL_WEB_ROOT` 之外静态资源回退顺序**：`lib.rs:637-661` 已读，但 exe 同目录 `../share/cocktail/web` 在安装包中的实际布局未验证。
11. **`windows-smoke.yml` 触发条件**：本轮未读全文（评审 D-16 称仅构建 zip+health）。
12. **前端新页面完整性**：AboutPage/VersionBadge/Wordmark/UnitsPage 仅读部分代码；关于页数据失败静默默认"—"（C-07）未复核是否已修。
13. **项目方案.md 行号不稳定**：审计期间观测到 844/684 两种行数，J 章行号需按最终版本重定位。
14. **`.trae` 文档与实现差异**：仅按标题/头部与评审引用抽样，未逐节对照。

---

## M. 评审发现 → 当前工作树状态对照表（文档作者最重要的一张表）

> 说明：`.review/` 的 4 份 area 报告是本轮之前对同一工作树早期状态的评审。审计期间（21:00–21:14）代码又有一批未提交改动，导致部分发现已修复或部分修复。**写文档时以本表"当前状态"列为准，历史发现只能当背景。**

| 评审项 | 原问题摘要 | 当前状态 | 证据（当前工作树） |
|---|---|---|---|
| A-01 Docker 控制台/玩家/优雅 stop 走 `docker exec` | 命令链无效、stop 等满 30s 强杀 | **基本修复（未实测容器）**：新增 `attach_stdin`/`attach`，process 主路径改 attach | `cocktail-init/src/runtime.rs:418-546`、`process.rs:567,877,946` |
| A-02 世界下载混入备份目录/恢复清空实例 | 数据全损风险 | **已修复**：导出写 `data/exports/`；列表按目录隔离 | `instance/registry.rs:2929-2960`；`handlers/worlds.rs:72` |
| A-03 恢复非原子、无回滚 | 解压失败毁实例 | **修复（原子+回滚）**，恢复前自动快照未复核 | `cocktail-init/src/files.rs:483-544,860-880` |
| A-04 计划任务吞错推进 | 定时备份可能是假象 | **未见修复**（`let _ =` 仍在） | `instance/registry.rs:1908-1963` |
| A-05 远端实例卡 Starting/Stopping | 永久"启动中" | **已修复**：节点离线 120s 回收 | `instance/registry.rs:1111-1197` |
| A-06 端口冲突只查面板 | 改端口静默撞车 | **未复核/部分**（properties 改端口路径仍在） | `instance/registry.rs:1308-1319` |
| A-07 spawn 失败残留 Starting | 无法自愈 | **未复核** | `instance/registry.rs:451-478` |
| A-08 10 个模块死代码 | 评审高估能力 | **已处置**：移入 `experimental/`，`lib.rs` 不再编译 | `lib.rs:1-37`；`experimental/README.md` |
| A-09 备份 ID 同秒覆盖 | 修在死代码上 | **未复核**（真实 zip 路径仍在 init） | `cocktail-init/src/files.rs:280-288` |
| A-10 TPS 依赖注入命令与英文日志 | Vanilla 永远 None | **未见修复** | `cocktail-shared/src/runtime_util.rs:79-107`、`process.rs:1046-1052` |
| A-11 玩家名 URL 注入换行 | 垂直越权 | **未见修复**（本轮未复核 players 参数校验） | `instance/registry.rs:1743-1774`、`handlers/players.rs:199` |
| A-12 properties 全量重写/端口漂移 | 丢注释、端口漂移 | **未见修复**；已补审计 | `util.rs:86-113`、`registry.rs:1303` |
| A-13 删除实例不删数据/备份/计划 | 磁盘泄漏、悬空任务 | **未见修复** | `instance/registry.rs:774-783` |
| A-14 克隆运行中/跨节点 | 数据不一致 | **未见修复** | `instance/registry.rs:2028-2074` |
| A-15 崩溃 2s 无限重启 | 无退避 | **未复核** | `instance/registry.rs:1628-1637` |
| A-16 Windows 磁盘预检用 `df` | 预检静默失效 | **未见修复** | `instance/registry.rs:2132-2155` |
| A-17 崩溃 Webhook 单次 best-effort | 丢告警 | **未见修复**（重试队列在 experimental） | `util.rs:422-438` |
| A-18 supervisor 失败/超时伪造 Stopped | 状态不可信 | **未复核** | `supervisor.rs:545-553,633-639,691-723` |
| A-19 审计覆盖不足 | properties/插件/计划无审计 | **大幅修复**：registry.rs 40 处 audit（含 `file.*`、`backup.*`、`world.*`、`instance.*`） | `instance/registry.rs`（grep `util::audit`） |
| A-20 上传/下载全内存 | OOM 风险 | **未见修复** | `handlers/files.rs:84-98`、`handlers/worlds.rs:47-55` |
| B-01 Windows process Unit 路径非法 | 100% 启动失败 | **已修复**：id 安全化后再拼 `data/logs` | `unit_driver.rs:133-140,254` |
| B-02 Unit 强制终止 | 有状态服务丢数据 | **已修复**：`stop_mode` 默认 graceful + `grace_secs` | `unit_driver.rs:41-127,344-365,796-850` |
| B-03 容器 stop 失败仍写 inactive | 状态撒谎 | **未复核/部分** | `unit_driver.rs:833-860` |
| B-04 无 readiness/端口预检 | healthy 空洞 | **已修复**：端口预检 + TCP readiness（5s） | `unit_driver.rs:308-342,573-625` |
| B-05 不自动重启 | desired 矛盾 | **已修复**：指数退避 2/4/8…60s + 上限 | `unit_driver.rs:408-460,877-1010` |
| B-06 Job 无 deadline/不可取消 | 请求挂死 | **已修复**：`COCKTAIL_JOB_TIMEOUT_SECS` 默认 1800 + 运行中取消标志 | `jobs.rs:39-60` |
| B-07 通用 Unit Job 重启后 Unknown | 永久进行中 | **未复核** | `jobs.rs` recover |
| B-08 Unit 无可观测性 | 无日志/指标/事件 | **部分修复**：`/system/units/{id}/logs` + `emit_unit_event`；指标仍无 | `api/mod.rs:35-38`、`unit_driver.rs:1385-1400` |
| B-09 容器名 32bit 空间 | 可能撞名 | **未见修复** | `cocktail-shared/src/runtime.rs:8-20` |
| B-10 容器 workdir 相对路径当 bind mount | 默认 spawn 失败（推断） | **未见修复**，README 已提示绝对路径 | `unit_driver.rs:254` |
| B-11 Agent 无 seq/ack、无心跳超时 | 命令丢失、假在线 | **未复核** | `cluster.rs`、`agent_runtime.rs` |
| B-12 Unit 操作无审计 | 无法追责 | **已修复**：system.rs 10 处 audit | `handlers/system.rs:282,366,419,444,480,493,541,560,585,604` |
| B-13 Unit 权限=settings、env 明文 | host RCE 面 | **未见修复**（权限仍 settings/view） | `lib.rs:677-692`、`units.rs:411-429` |
| B-14 OpenAPI 死代码 | 幻想契约 | **已处置**（移入 experimental，未注册） | `experimental/openapi.rs`、`lib.rs` 无 mod |
| B-15 create/PUT desired 不启动 | API 语义矛盾 | **未复核** | `handlers/system.rs:203-292` |
| B-16 容器 `unless-stopped` 绕过控制面 | 崩溃循环被掩盖 | **未复核** | `cocktail-init/src/runtime.rs:186-189` |
| B-17 units 是 instances 投影 | "Unit 主数据"假象 | **仍存在**（设计如此，P3b 前） | `units.rs:162-405`、`state.rs:265-288` |
| B-18 Agent 重启不 adopt | 孤儿进程/双实例 | **未复核** | `agent_runtime.rs:41-42,160-180` |
| C-01 危险操作无确认 | 误点丢数据 | **大幅修复**：`confirmDanger` 10 处调用；是否覆盖删实例/重置世界未逐一复核 | `admin/src/confirm.ts`、`App.tsx` 8 处、`UnitsPage.tsx:166,216`、`AutomationsPage.tsx:186` |
| C-02 Unit/Job 无 UI | 新平台不可见 | **已修复**：新增 UnitsPage（units/jobs 双 pane、日志、动作、取消） | `admin/src/UnitsPage.tsx`、`App.tsx:127` |
| C-03 WS 无重连/回填 | 状态冻结 | **已修复**：`useLiveSocket` 指数退避 + onReconnect 回填 | `admin/src/useLiveSocket.ts:1-114`、`App.tsx:127` |
| C-04 全局网络权限词 `network` 不存在 | 菜单不可达 | **已修复**：改为 `netops.view` | `App.tsx:122` vs `auth.rs:191` |
| C-05 教程进度假/内存 | 0% 误导 | **部分修复**：进度仍内存、`/tutorials/mine` 已存在（前端是否消费未复核） | `handlers/tutorial_api.rs:41-97` |
| C-06 长任务遮罩不可取消 | 整页锁死 | **未复核** | `BusyOverlay.tsx:60-79` |
| C-07 关于页/品牌资产未提交 | 构建断裂风险 | **已存在**（untracked）：AboutPage/VersionBadge/Wordmark/about.css/globals.d.ts/licenses | `git status`；`admin/src/AboutPage.tsx` |
| C-08 外部 CDN 依赖 | 离线退化 | **未复核** | `admin/index.html:22-25`、`index.css:1` |
| C-09 成功提示渲染成红色 | 语义误导 | **未复核** | `App.tsx:1364-1373`、`App.css:1307-1319` |
| C-10 插件表单串数据 | 配置错乱 | **未复核** | `ExtensionsPage.tsx:94-102,179-204` |
| C-11 玩家操作无确认/无刷新 | 不知道是否生效 | **部分修复**：confirmDanger 有调用；列表刷新未复核 | `App.tsx:1942` 附近 |
| C-12 侧栏假指标 | 编造数据 | **声称已修**（README:101），本轮未逐行复核 | `InstanceRail.tsx` |
| C-13 权限快照不刷新 | 角色变更不生效 | **未复核** | `App.tsx:270-278`、`api.ts:596-609` |
| C-14 无 ErrorBoundary/巨型 App | 白屏风险 | **未复核**（App.tsx 仍 3000+ 行） | `admin/src/App.tsx` |
| C-15/C-16/C-17 文案/校验/分页 | 体验问题 | 未复核 | 见 area-c |
| C-18 更新页半截 | 只能跳 GitHub | 未复核 | `UpdatePanel.tsx:59-99` |
| D-01 凭据存储文档 vs 实现 | 文档宣称不存在机制 | **已修复（代码+文档）**：后端下发 HttpOnly Cookie；前端 token 只存内存 | `handlers/auth.rs:91-122`、`api.ts:542-594`、README:139-140 |
| D-02 2FA 可无验证关闭 | 被劫持会话可关 2FA | **已修复**：需密码 + TOTP，失败写审计 | `handlers/auth.rs:558-630,795-900` |
| D-03 插件 Token 等同超管 | 恶意插件 owner 权限 | **已修复**：`plugin` 角色 + 路径白名单；`COCKTAIL_API_TOKEN` 才是 owner | `lib.rs:919-1055`、`auth.rs:245-274` |
| D-04 手写密码学 | 无第三方审计 | **仍存在**（自实现 ChaCha20/Poly1305/SHA256/HKDF） | `crypto.rs:1-440` |
| D-05 死代码模块群 | 测试虚高 | **已处置**：移入 experimental | `experimental/` |
| D-06 三套权限词表 | 漂移 | **部分修复**：`network` 已改 netops.view；仍无集中路由权限表 | `lib.rs:675-829` |
| D-07 默认 0.0.0.0 | 明文暴露 | **仍存在**（只 warn） | `lib.rs:613-623` |
| D-08 Token 走 URL | 泄漏面 | **仍存在**（下载/WS `?token=`） | `lib.rs:1100-1107` |
| D-09 登录锁定内存态 | 重启清零 | **仍存在**；容量淘汰已安全化 | `auth.rs:27-121` |
| D-10 审计双写/覆盖 | 不一致 | **部分修复**（覆盖扩大）；仍双写、非单一存储 | `util.rs:387-419` |
| D-11 插件宿主 token 缺失 fail-open | 暴露面 | **未复核**（dotnet 侧本轮未读） | `dotnet/Cocktail.PluginHost/Program.cs` |
| D-12/D-13/D-14 SSO/i18n/OpenAPI 幻象 | 误判能力 | **已处置**（experimental） | `experimental/` |
| D-15 社区/QQ/教程深度 | 无自助闭环 | 未复核 | `community.rs`、`qqbot.rs` |
| D-16 CI 无 Windows 测试 | Windows 回归不可见 | **已修复**：checks.yml 新增 windows-latest test job | `checks.yml:23-32` |
| D-17 版本不一致/仓库卫生 | 版本对不上 | **部分修复**：README 安装示例改 `<version>`；Cargo/package.json 一致 26.4.11-DP；`.kagent` 等仍在 | `Cargo.toml:17`、`package.json:4` |
| D-18 Windows 密钥 ACL | 同机可读 | **仍存在**（仅 unix 0600） | `secrets.rs:82-90` |

> 结论：74 条评审发现中，**约 30 条已在当前工作树修复或部分修复**（含全部 P0 安全/数据类 D-01/D-02/D-03、A-02/A-03、C-02/C-03、B-01/B-02/B-04/B-05/B-06）。这意味着**旧评审报告本身也已落后于代码**，文档作者不能直接引用"评审说 XX 有问题"。

---

## N. 审计可复现命令（供复核）

```powershell
# 环境变量全表
Select-String -Path crates\**\*.rs -Pattern 'env::var(_os)?\("([A-Z_0-9]+)"'
git grep -n 'COCKTAIL_' -- '*.rs' '*.md'

# 路由与权限
Get-Content crates\cocktail-control\src\api\mod.rs
Select-String -Path crates\cocktail-control\src\lib.rs -Pattern 'fn required_perm|fn is_mutation|fn plugin_path_allowed|fn auth_middleware'
Get-Content crates\cocktail-control\src\auth.rs

# 数据布局与数据库表
Select-String -Path crates\cocktail-control\src\db.rs -Pattern 'CREATE TABLE'
git grep -n 'PathBuf::from("data")' -- crates

# 前端入口
git grep -n 'PLANE_LINKS\|const MORE_TABS\|confirmDanger\|useLiveSocket' -- admin/src
git grep -n 'localStorage\|Set-Cookie' -- admin/src crates

# CI / 发布
Get-ChildItem .github\workflows | ForEach-Object { Get-Content $_.FullName -TotalCount 20 }
Get-Content scripts\release\rules.toml
```

---

## 附：给文档作者的 10 条硬规则（基于本审计）

1. 只写 `experimental/` 之外、当前工作树可达的能力；`experimental/README.md` 清单里的东西一律不得写进功能表。
2. 区分"已实现且可用 / 已实现有缺陷 / 仅后端无 UI / 未接线"；矩阵用 §C 的状态列。
3. 每条能力尽量给 `文件:行号`；文档正文可只在开发者章节保留行号，用户章节用行为描述。
4. 安全表禁止写"不存在于当前代码"的机制（尤其备份 vault 双重校验、HTTPS 自动 Secure）。
5. 环境变量表与 §E 对齐；新增变量必须来自 `env::var` 实际调用点。
6. 数据布局与 §F 对齐；不要把 `state.json` 写成主存储。
7. 平台矩阵必须写：Windows embedded / Unix detached、Windows 管理员需求、容器引擎依赖、Windows process Unit 历史缺陷已修但无回归证据。
8. 版本章节写"发布流水线从 git tag 计算并注入"，不要写"工作树版本自动跟随 tag"。
9. 权限表按 `auth.rs:173-319` 的实际权限词与角色交集写，不要按产品愿望写（如 admin 无 nodes.manage）。
10. 任何"未验证"项不得进正文；最多放"已知限制/待验证"小节并标注验证方式。

---

_审计产出：`.review/doc-audit.md`（本文件）。事实以代码为准；评审报告 `.review/*` 仅作线索，其中已修复项以本文件 §A/§C/§G 标注为准。_
