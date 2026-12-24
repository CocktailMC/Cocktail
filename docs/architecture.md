# Cocktail 架构说明

浏览器通过 HTTP 和 WebSocket 访问控制面。控制面负责鉴权、持久化和调度，把实例进程与文件操作交给运行时。排查故障时，先确认请求停在控制面、数据库还是运行时，再查看相应服务日志。

## 1. 组件与二进制

| 组件 | 产物 | 入口 | 职责 |
|---|---|---|---|
| 控制面 | `cocktail-control` | `crates/cocktail-control/src/main.rs` → `run_plane`（`lib.rs`） | Axum HTTP + WebSocket API、鉴权、PostgreSQL / SQLite / MySQL、调度器/reconciler、静态站点托管 |
| 节点 Agent | `cocktail-agent` | `crates/cocktail-control/src/bin/cocktail-agent.rs` → `agent_runtime.rs` | 连主控 `/api/v1/agent/ws`，执行远端 Apply/Stop/Command |
| 运行时执行器 | `cocktail-init` | `crates/cocktail-init/src/main.rs` | stdin/stdout JSON-RPC 2.0 工作进程：实例进程/容器/文件/JRE/备份/世界 |
| 独立运行时管理器 | `cocktail-runtime` | `crates/cocktail-init/src/bin/cocktail-runtime.rs`、`serve.rs` | `--serve <socket>`：Unix domain socket 上的 detached manager，监督实例与 Unit |
| 插件 SDK | crate `cocktail-plugin-sdk` | `crates/cocktail-plugin-sdk/src/lib.rs` | 插件开发接口 |
| WASM 插件 | 4 个 `cdylib` | `crates/plugins/{watchdog,speclint,gameops,esplus}` | 事件订阅/规格校验/游戏运营/经济；CI 以 `wasm32-unknown-unknown` 构建 |
| 管理端 | 静态站点（Vite + React） | `admin/`，`App.tsx` / `hashRoute.ts` | 页面/面板、WS 实时通道 |
| .NET 插件宿主（可选） | `dotnet/Cocktail.PluginHost` | 外部进程 | 由 `COCKTAIL_PLUGIN_HOST` 指定；默认宿主是 WASM 进程内 |

## 2. 两种运行时形态

| 形态 | 默认平台 | 传输 | 行为 |
|---|---|---|---|
| embedded | Windows（Unix 可强制） | control ↔ `cocktail-init` 子进程 stdin/stdout JSON-RPC | control 退出时子进程随之退出；Windows 上 detached 被禁用 |
| detached | Unix（Windows 禁用） | Unix domain socket | control 连接 `cocktail-runtime --serve`；control 重启不杀 manager，manager 崩溃由新 control 接管 |

- embedded 由 `lib.rs` 的 `try_spawn_init()` 拉起，走 `init_client.rs` 与 supervisor。
- detached 由 `runtime_host.rs` 管理：socket 不存在则拉起 `cocktail-runtime --serve`，断线 3s 重连；socket 路径默认 `$XDG_RUNTIME_DIR/cocktail/runtime-<deployment>.sock`，不可用时回退 `data/runtime.sock`。
- 强制开关：`COCKTAIL_RUNTIME_EMBEDDED=1` 回到 embedded；`COCKTAIL_RUNTIME_DISABLED=1` 禁用 detached；Windows 上 `serve.rs` 明确拒绝 detached。
- 进程内调用 `init_call()` 优先走 detached client，其次 supervisor，最后（仅测试构建）进程内直调；生产环境两者都不可用时返回错误。
- 热接管：`instance::reattach_running()` 在启动时认回仍在跑的进程/容器；Windows 通过命名管道继续写控制台（init `--stdin-bridge`）。
- **未验证**：真实 detached 接管、Windows 命名管道接管均未在本轮实测。

```text
                 浏览器（admin/ React SPA，hash 路由）
                    │  HTTP /api/v1/*  +  WS /events/ws、/instances/{id}/logs/ws
                    │  认证：HttpOnly Cookie / Bearer / ?token（下载·WS）
                    ▼
┌─────────────────────────────────────────────────────────────┐
│ cocktail-control（Axum 0.8 + PostgreSQL / SQLite / MySQL）  │
│  auth 中间件(CSRF+RBAC+机器 Token+插件白名单) → handlers      │
│  scheduler(15s) / reconciler(10s) / ops / plugin_bridge      │
└───────┬───────────────────────────────┬─────────────────────┘
        │ embedded: stdio JSON-RPC       │ detached(Unix): Unix socket
        ▼                                ▼
┌───────────────────────┐        ┌──────────────────────────────┐
│ cocktail-init（子进程）│        │ cocktail-runtime --serve      │
│ 实例进程/容器/文件/    │        │ 监督实例与 Unit              │
│ JRE/备份/世界/7z       │        │ control 重启不退出            │
└───────┬───────────────┘        └──────────────────────────────┘
        │ spawn / docker|podman API
        ▼
   Minecraft Java 进程 / 容器 / 通用 Unit 进程
        │
        └─(远端)──► cocktail-agent ──WS /api/v1/agent/ws──► 主控
```

## 3. 启动链路

`run_plane`（`crates/cocktail-control/src/lib.rs`）的执行顺序：

1. 初始化 tracing（`RUST_LOG` 过滤），读取部署数据库配置并建立连接池（`db_config.rs`）；已有 SQLite 部署沿用 `data/cocktail.db`。
2. 载入数据库中的实例与计划任务状态（`state.rs`）；旧 SQLite 部署首次升级迁移 `data/state.json` 的计划任务。
3. `units::sync_snapshot`：把实例快照投影到 `units`/`unit_state`（见 §7 的缺陷说明）。
4. 启动运行时宿主：detached（Unix 默认）或 embedded 子进程；失败时告警并继续（密钥等能力降级到本地文件）。
5. 事件通道：`spawn_event_applier` + detached/init 事件消费者。
6. `instance::reattach_running()` 认回运行中实例；`jobs::recover()` 收敛上次未完成的 Job。
7. 周期任务：scheduler（15s）、reconciler（10s）、`ops::spawn`。
8. 组装 Router：API + CORS + 安全响应头 + Trace（`api_router` / `app`）。
9. 解析管理端静态目录 `resolve_web_root()`：`COCKTAIL_WEB_ROOT` → `./web` → `admin/dist` → exe 同目录 `web`、`../share/cocktail/web`。
10. 绑定 `COCKTAIL_BIND`。控制面和安装器均默认使用 `127.0.0.1:11011`。控制面启动时解析一次地址，配置无效时停止启动，显式选择非回环地址时记录告警。

## 4. 请求链路

```text
HTTP 请求
  → TraceLayer
  → 安全响应头中间件（hardening::security_headers）
  → CORS（默认本机 5173/11011 四个来源 + COCKTAIL_CORS_ORIGINS，allow_credentials）
  → DefaultBodyLimit（API 请求体上限 8 MiB；文件上传处理内另有 2 GiB 上限）
  → auth_middleware：
        取 token（Authorization Bearer → Cookie cocktail_token → 白名单路径的 ?token）
        → 区分机器 Token（COCKTAIL_API_TOKEN=owner 级；插件 Token=受限 plugin 角色）
        → 插件 Token 路径白名单校验
        → 写请求 CSRF 校验（非机器 Token；比较 x-cocktail-csrf 与会话 csrf）
        → required_perm(method, path) 计算权限词 → auth::can(role, perm)
        → 注入 actor，进入 handler
  → handler → 领域模块（instance/units/unit_driver/jobs/...）→ 运行时 RPC 或数据库访问层
```

- 权限词由 `required_perm()`（`lib.rs`）按路径前缀/方法计算，角色 → 权限词映射在 `auth.rs::permissions()`；`can()` 对 superadmin 直通。
- 公开路由（无鉴权，`lib.rs`）：`/health`、`/setup`、`/setup/database/test`、`/auth/login`、`/agent/ws`、`/update/status`、`/update/assets`、`/tutorials`。
- 错误语义见 [API 文档](./api.md)；鉴权细节见 [安全文档](./security.md)。

## 5. 状态与持久化

**主存储**：首次部署选择 PostgreSQL（推荐）、SQLite 或 MySQL，`db.rs` 提供业务存储接口，`db_backend.rs` 提供参数绑定、事务和各引擎连接，`db_config.rs` 负责连接池与主备切换。主要表：

`panel_settings`、`admins`、`sessions`、`login_attempts`、`nodes`、`instances`、`netops_rules`、`player_profiles`、`global_bans`、`tickets`、`player_actions`、`audit_log`、`automations`、`jobs`、`job_deps`、`job_events`、`resource_locks`、`units`、`unit_state`、`unit_instances`、`control_state`、`cocktail_db_identity`。

- 实例、Unit 投影和计划任务（`schedules`、`next_run_at`、`enabled`）在同一数据库事务内持久化。SQLite 保留 `data/state.json` 兼容快照，旧版迁移时读取一次；外部数据库以数据库数据为准。
- PostgreSQL / MySQL 可配置已同步的备库。设置阶段核对复制集群标识；连接分配时检查集群身份与可写状态，自动连接到晋升后的可写备库。事务始终留在原连接，复制、隔离旧主库和晋升由数据库 HA 系统提供。
- 审计双写：数据库 `audit_log`（主查询，支持 action/instance/actor/q 过滤）+ `data/audit.jsonl`（兼容追加）；旧 jsonl 启动时迁入数据库并改名 `.migrated`。
- 密钥：`data/master.key`；passphrase 模式另有 `data/master.salt`。Unix 0600，Windows 无 ACL 处理（**未验证**）。

### 首次配置与写库选择

首次配置由 `setup_lock` 串行处理。执行数据库配置的阻塞任务同时持有 `persist_lock`，客户端断开后，后台任务结束前仍会保持互斥。配置成功后切换业务连接池和审计连接池，再通过事务创建最高管理员和会话。

外部数据库的两个连接池共用写库选择。每次借出连接时检查角色与 `cocktail_db_identity`，并拒绝已切离的端点。切换后尝试把选择写入 `database-writer.json`。重启时仅采用集群标识匹配的记录，随后仍需通过可写性检查。部署和演练步骤见[运维手册](operations.md#首次部署数据库与主备切换)。

## 6. 实例状态机与 reconcile

- 实例主数据在 `instances` 表；工作目录 `data/instances/<id>/`。
- 观测状态由控制面内存 + `unit_state` 投影维护；启动/停止动作经 init/runtime 执行后写回。
- `reconciler` 每 10s 对齐观测与期望；`scheduler` 每 15s 触发计划任务。
- 远端实例：节点离线 120s 后回收 Starting/Stopping 卡死状态（`instance/registry.rs`）。
- 已知缺陷（审计 M 章）：
  - 删除实例只移除记录并停止进程，不删数据/备份/计划任务（设计语义；管理端二次确认文案已明确）。代价是磁盘与计划任务可能悬空（A-13），需运维手工清理。
  - 进程 spawn 失败回滚 `Crashed` / `desired=false`（A-07 已修）；回滚前发出的迟到 `Starting` 事件不再覆盖回滚结果；`Starting` 180s 回收已实现；端口账本统一（含 properties）、玩家名校验与命令注入防护已修。
  - 崩溃后 2s 无限重启，无退避（A-15，**未复核**；`auto_restart` 逻辑仍在）。
  - `server.properties` 运行中改端口可能与实际监听漂移（A-12，未见修复）。
  - Windows 磁盘预检走 `df` 导致静默失效（A-16，未见修复）。

## 7. Unit / Job / Driver 状态机

### 7.1 Unit

- Unit 是通用被管对象（`units` 表 + `unit_state` + `unit_instances`）。现状：Minecraft 实例会投影为 Unit，`units` 表**仍是 instances 的只读投影**（B-17，设计如此，P3b 前不消除）。
- 通用 Unit 由 `kind`（`service` / `container`）+ `driver`（`process` / `container`）+ `spec` 描述；`desired` 为 `active` / `inactive`。
- 创建/PUT 时 `desired=active` **会**触发 activate/deactivate Job（B-15 已修）；若激活失败，创建请求返回 502 `unit ... created but activation failed`。显式 `/activate` 仍可用。

### 7.2 Driver

| Driver | 适用 kind | 主要字段 |
|---|---|---|
| `process` | service | `command`、`args`、`workdir`、`port`、`stop_mode`、`grace_secs` |
| `container` | container | `image`、`engine`（docker/podman）、`command`、`args`、`workdir`、`port`、`container_port`、`memory_mib`、`cpu_limit`、`env`、`stop_mode`、`grace_secs` |

- 停止默认 `graceful`，超过 `grace_secs`（默认 30，范围 1–3600）补发 force；容器场景 `stop_mode/grace_secs` 目前只是控制面预算，运行时仍 `stop+remove`（有缺陷）。
- 启动前端口预检；有 `port` 时 TCP readiness 探针最多 5s（200ms 间隔），未就绪不写 `healthy`。
- reconcile 按 `UnitSpec.restart.policy` 指数退避（2/4/8…上限 60s，单周期最多 5 次）；attempts 仅进程内，控制面重启清零；崩溃循环不因一次“启动成功”清零 attempts，只有连续稳定存活 60s 才重置预算（显式 activate 重新获得预算）。
- Unit 日志：`data/logs/<safe_id>.console.log`，经 `GET /api/v1/system/units/{id}/logs` 读取。
- 容器名 `cocktail-unit-<id 前 12>`；`container` driver 的 workdir 需绝对路径，相对路径会被当 bind mount 导致启动失败（B-10，**未实测**）。

### 7.3 Job

- `JobState` 13 态：`queued` / `blocked` / `ready` / `leased` / `dispatched` / `running` / `cancelling` / `succeeded` / `failed` / `timed_out` / `cancelled` / `unknown` / `superseded`；合法迁移表在 `crates/cocktail-unit/src/state.rs`。
- 单 Job 执行预算 `COCKTAIL_JOB_TIMEOUT_SECS`（默认 1800s）；超时收敛为 `timed_out`。
- 运行中取消为 best-effort：置内存取消标志，watchdog 每 500ms 轮询并收敛为 `cancelled`；控制面重启后未完成 Job 由 `jobs::recover()` 收敛为 `cancelled`/`unknown`。
- `COCKTAIL_JOBS=0` 可关闭 Job 记录并退回直执行。
- 幂等：请求可带 `Idempotency-Key`；unknown 状态的 Job 需换新 key 重试。

## 8. 备份与世界导出流程

- **备份**：由 `cocktail-init` 生成 zip，落在 `data/backups/<instance_id>/`；创建/删除/恢复/预览经 `/instances/{id}/backups*`。备份 ID 为 `<timestamp-millis>-<8hex>.zip`（同秒不再冲突，A-09）；备份 / 恢复 / 删除 / 预览会拒绝含路径穿越的 ID（400 `非法备份名`）。
- **恢复**：控制面先要求实例已停止，并做运行时观测确认无存活进程；随后自动创建恢复前快照（快照失败则取消恢复；工作目录不存在时跳过并告警；不裁剪保留数；**快照不会覆盖被恢复的那个备份**），再完整解压到 `.cocktail/tmp/` staging → 旧目录改名 `.pre-restore-<ts>` → 原子替换 → 失败回滚；损坏备份失败时原 workdir 保留（`cocktail-control/src/instance/registry.rs`、`cocktail-init/src/files.rs`）。实现已落地，**实际验证状态见验收报告**，未见证据前不写成“已保证”。
- **世界导出 / 下载**：两者都写 `data/exports/<instance_id>/`，文件名带随机后缀（`<world>-<stamp>-<rand>.zip`），24h 清理；与备份目录隔离（A-02 修复），不进入备份列表；下载走 `/worlds/{world}/download`。世界导入先完整解压再原子换入，损坏 zip 保留旧世界（A-02/A-03 回归覆盖）。
- **有缺陷 / 待验收**：世界重置后端直接 `remove_dir_all`，无服务端确认/自动备份（管理端已要求输入名称确认）；备份 ID 同秒冲突已修（时间戳 + 随机后缀，A-09）；世界导入先完整解压再原子替换、损坏 zip 保留旧世界；计划任务失败有 60s 重试与连续 5 次自动停用（A-04 已修），连续失败次数保存在数据库 control_state 中。
- 备份格式仅本地 zip；S3/WebDAV/内容寻址在 `experimental/`，**未接线**。

## 9. 插件宿主（WASM + .NET）

- 宿主默认进程内 WASM（Extism），host 标识 `wasm://in-process`；`COCKTAIL_PLUGIN_HOST` 可指向 .NET 宿主 `dotnet/Cocktail.PluginHost`。
- 目录：`COCKTAIL_PLUGIN_DIR`（默认 `data/plugins`）、`data/extensions`、状态 `data/plugin-state.json`；`COCKTAIL_PLUGIN_AUTOSTART=1` 默认自启动。
- 事件：默认只转发状态类事件；`COCKTAIL_PLUGIN_EVENTS=all|1` 才转发日志/指标/下载进度。
- 扩展 API：`/extensions`（列表/重载/启停）、插件 UI/API 代理 `any /api/v1/ext/{plugin_id}/{*rest}`。
- 插件机器 Token：`COCKTAIL_PLUGIN_TOKEN` 或自动生成 `data/.plugin-token`；对应受限 `plugin` 角色 + 路径白名单（`/instances*` 全量、`/nodes` 只读、`/events` 只读、`/tutorials`、`/health`）。
- Extism 从本地文件加载插件，禁用内置 HTTP 客户端和远程模块注册。插件通过 SDK 的 `cocktail_http` 宿主函数访问网络，需具备 `net.fetch` 权限。
- 插件包无签名；插件 Token 仍可读实例文件与环境（已知安全边界，见 [安全文档](./security.md)）。

## 10. 多节点 Agent

- `cocktail-agent` 以 `COCKTAIL_PLANE`（默认 `http://127.0.0.1:11011`）+ 必填 `COCKTAIL_NODE_TOKEN` 连接 `/api/v1/agent/ws`。
- 协议版本在 `cocktail-shared/src/proto.rs`；现状为心跳 + 命令下发（Apply/Stop/Command）。
- 已知缺陷：seq/ack 未持久化、心跳无超时、agent 重启不 adopt 运行中实例（B-11/B-18，**未复核**）；远端 Starting/Stopping 120s 回收已实现（A-05 已修）。
- 远端网络监控是否存在**未复核**（部分旧评审说法可能已过时）；跨节点克隆只落本地（A-14）。

## 11. 失败语义与已知缺陷汇总

| 场景 | 当前语义 | 状态 |
|---|---|---|
| 控制面重启 | 实例进程被热接管；未完成 Job → cancelled/unknown；Unit 重启计数清零 | 可用（真实接管未实测） |
| 运行时（init/manager）不可用 | `init_call` 返回错误，调用方决定是否降级；密钥等有本地文件回退 | 可用 |
| 实例崩溃 | 2s 无限重启，无退避 | **有缺陷**（未复核） |
| 远端节点离线 | 120s 后回收 Starting/Stopping | 可用 |
| 插件宿主崩溃 | 事件转发停止；autostart 负责重启 | 未验证 |
| 服务停止 | 默认优雅，超时 force；容器 stop 失败向上传播并保留 `failed` + last_error，不伪装 `inactive`（B-03 已修）；`DELETE` 默认 409/502，`?force=true` 才删 | 单测覆盖；真实容器未验证 |
| 长任务超时 | Job `timed_out`；HTTP 请求同步等待（embedded） | 可用 |

**未接线能力**（不得写入功能表）：SSO/OIDC/LDAP、自定义 RBAC/API Key、S3/WebDAV 备份、Prometheus/告警/诊断、Webhook 重试、OpenAPI 契约、i18n、workflow 引擎。清单见 `experimental/README.md`。

## 12. 相关文档

- 部署与运维：[operations.md](./operations.md)
- 安全模型与边界：[security.md](./security.md)
- Unit/Job/Driver 使用：[units.md](./units.md)
- API 端点与错误约定：[api.md](./api.md)
