# Cocktail API 参考

以下路径均相对于 `/api/v1`。接口按任务分组，完整路由见[控制面路由表](../crates/cocktail-control/src/api/mod.rs)。

## 1. 基础约定

- 基址：`http://<host>:11011/api/v1`（无 API 版本协商，路径固定）。
- 内容类型：请求/响应默认 `application/json`；文件下载为 `application/octet-stream` + `Content-Disposition`。
- 认证（三种，见 [安全文档](./security.md)）：

| 方式 | 头/参数 | 适用 |
|---|---|---|
| Cookie | `Cookie: cocktail_token=<token>` | 浏览器 |
| Bearer | `Authorization: Bearer <token>` | 脚本、机器 Token、插件 |
| 查询参数 | `?token=<token>` | 仅 GET/HEAD 且路径白名单：`/files/download`、`/worlds/download`、`/backups/download`、`/logs/ws`、`/events/ws`；其中 `/backups/download` 分支当前无对应路由（死分支） |

- 使用管理员会话访问受保护的写接口（非 GET/HEAD/OPTIONS）时必须带 `X-Cocktail-CSRF: <csrf_token>`；**机器 Token 豁免**。
- 申请幂等：可带 `Idempotency-Key`（Job 类动作去重）。
- 登录请求体上限为 4 KiB，初始化与首次数据库检测为 64 KiB。其他 JSON 请求默认上限为 8 MiB，文件上传路由单独放宽到 2 GiB。
- 控制面对 API 响应设置 `Cache-Control: no-store`。管理端的 WebSocket 握手与下载使用同源 Cookie。

## 2. 错误约定

| 状态码 | 含义 | 响应体示例 |
|---|---|---|
| 401 | 未提供 token / 会话过期 / 机器 Token 无效 | `{"error":"未授权：请登录或提供有效 Token"}` |
| 403 | CSRF 校验失败、权限不足、插件 Token 路径越界 | `{"error":"权限不足：需要 settings 权限（当前角色 admin）","code":"forbidden","required":"settings"}` |
| 404 | 资源不存在 | `{"error":"... not found"}` |
| 400 | 参数非法（未知状态、校验失败等） | `{"error":"unknown job state: ..."}` |
| 409 | 冲突（如重复初始化、重复创建） | `{"error":"..."}` |
| 429 | 登录/接口限流 | `{"error":"..."}` |
| 502 | Unit 已创建但激活失败（`desired=active` 场景） | `{"error":"unit ... created but activation failed: ..."}` |
| 503 | 数据库连接或认证查询暂时失败 | 认证中间件返回 `code: "db_unavailable"` 和 `Retry-After: 5`，客户端应保留会话 |

- 常规错误体结构为 `{ "error": string }`；权限错误额外带 `code`/`required`，插件越界带 `code: "plugin_path_forbidden"`。
- 前端解析以 `error` 文本展示为主，脚本判断请用 HTTP 状态码。

## 3. 公开端点（无鉴权）

| 方法 | 路径 | 说明 |
|---|---|---|
| GET | `/health` | 健康/版本/平台/插件宿主状态 |
| POST | `/setup/database/test` | 检测数据库连接和主备角色，已完成初始化时返回 403 |
| POST | `/setup` | 初始化最高管理员；已初始化再调用返回 409 |
| POST | `/auth/login` | 登录；失败限流 429 |
| GET | `/agent/ws` | 节点 Agent 通道（WebSocket 升级，节点 Token 协商） |
| GET | `/update/status` | 更新检查 |
| GET | `/update/assets` | 发布资产列表 |
| GET | `/tutorials` | 教程目录 |

### 首次部署请求

先读取 `GET /api/v1/health`。只有 `status=ok` 且 `setup_required=true` 时才进入初始化流程。数据库故障时可返回 `status=degraded`，此时应先恢复数据库。

向 `POST /api/v1/setup/database/test` 提交数据库对象。以下示例使用 PostgreSQL，单库部署可省略 `standby_url`。

```json
{
  "kind": "postgresql",
  "primary_url": "postgresql://cocktail:PASSWORD@db-a:5432/cocktail",
  "standby_url": "postgresql://cocktail:PASSWORD@db-b:5432/cocktail"
}
```

检测成功返回 `{"ok":true}`。MySQL 使用 `kind=mysql` 和 `mysql://` 地址。SQLite 只传 `{"kind":"sqlite"}`。检测阶段检查地址格式、可连接性和读写角色，空库检查、建表及复制标识校验在正式初始化时执行。

向 `POST /api/v1/setup` 提交管理员资料，将刚才检测的对象放在 `database` 字段中。以下为本机部署的请求结构，请替换密码占位符。

```json
{
  "panel_name": "Cocktail Manager",
  "username": "admin",
  "password": "REPLACE_WITH_PRIVATE_PASSWORD",
  "database": { "kind": "sqlite" }
}
```

成功响应包含会话、`csrf_token`、角色和到期时间，并设置会话 Cookie。省略 `database` 会使用当前已连接的库，新安装默认连接本地 SQLite。管理端向导默认推荐 PostgreSQL。安装请求中断后先查健康接口，若已有管理员则直接登录。

## 4. 鉴权与账号

| 方法 | 路径 | 权限词 | 说明 |
|---|---|---|---|
| GET | `/auth/me` | view | 当前用户、角色、权限快照、过期时间 |
| POST | `/auth/logout` | view | 撤销当前会话并清除 Cookie。数据库暂时不可用时返回 503，请重试 |
| PUT | `/auth/password` | view | 验证本人旧密码，撤销该账号所有旧会话并签发新会话 |
| POST | `/auth/2fa/setup` | 2fa.manage | 生成 TOTP 密钥/二维码；2FA 已启用时返回 400，需先关闭 2FA（密码 + 当前 TOTP）再重新绑定 |
| POST | `/auth/2fa/verify` | 2fa.manage | 校验并启用 |
| GET | `/auth/2fa/status` | view | 2FA 状态 |
| POST | `/auth/2fa/disable` | 2fa.manage | 关闭（需密码 + TOTP） |

所有已登录用户均可退出和修改自己的密码，仍需提供 CSRF 令牌。代他人重置密码走用户管理接口，要求 `users` 权限。教程进度写入仍需 `settings` 权限。

## 5. 实例域（`/instances*`）

### 5.1 生命周期与配置

| 方法 | 路径 | 权限词 | 说明 |
|---|---|---|---|
| GET | `/instances` | view | 实例列表 |
| POST | `/instances` | **instances.manage** | 创建实例 |
| GET | `/instances/{id}` | view | 详情 |
| PUT | `/instances/{id}` | **instances.manage** | 更新（字段校验见实现；改端口可能与实际监听漂移，A-12） |
| DELETE | `/instances/{id}` | settings | 删除记录并停止（**不删数据/备份/计划**，A-13） |
| POST | `/instances/{id}/start` | start | 启动 |
| POST | `/instances/{id}/stop` | stop | 停止 |
| POST | `/instances/{id}/restart` | stop | 重启 |
| POST | `/instances/{id}/command` | console | 发送控制台命令 |
| POST | `/instances/{id}/eula` | settings | 接受 EULA |
| GET | `/instances/{id}/logs` | view | 日志回填 |
| GET | `/instances/{id}/metrics` | view | CPU/内存/TPS/玩家（TPS 依赖核心输出，Vanilla 常为 null） |
| GET / PUT | `/instances/{id}/spec` | view / **instances.manage** | 声明式 spec（PUT 为 apply-spec） |
| POST | `/instances/{id}/clone` | settings | 克隆（跨节点只落本地，A-14） |
| GET | `/instances/{id}/preflight` | view | 启动前端口/磁盘/EULA 预检（Windows 磁盘项失效，A-16） |
| GET | `/instances/{id}/version-compare` | view | 版本比对 |
| POST | `/instances/{id}/version-rescan` | settings | 重新扫描版本 |

更新实例时，省略 `backup_hour` 保留原计划，传 `null` 关闭每日备份，传 0–23 设置执行小时。其中 `0` 表示午夜。

### 5.2 文件

| 方法 | 路径 | 权限词 | 说明 |
|---|---|---|---|
| GET | `/instances/{id}/files?path=` | files.read | 目录列表 |
| GET | `/instances/{id}/files/content?path=` | files.read | 读文件 |
| PUT | `/instances/{id}/files/content` | files.write | 写文件 |
| DELETE | `/instances/{id}/files/content?path=` | files.write | 删除 |
| GET | `/instances/{id}/files/download?path=` | files.read | 下载（支持 `?token=`） |
| POST | `/instances/{id}/files/upload?path=` | files.write | multipart 上传 |
| POST | `/instances/{id}/files/mkdir` | files.write | 新建目录 |
| POST | `/instances/{id}/import-archive` | plugins | 导入压缩包。可选查询参数 `args_json` 为 JSON 字符串数组，按 URL 查询参数编码，保留含空格的参数。未提供时兼容按空白分隔的 `args` |
| POST | `/instances/{id}/install-jar` | plugins | 安装服务端 jar |
| POST | `/instances/{id}/startup-jar` | plugins | 设置启动 jar |

### 5.3 装核 / 插件仓库

| 方法 | 路径 | 权限词 | 说明 |
|---|---|---|---|
| GET | `/cores/{core}/versions` | view | 核心版本列表 |
| GET | `/cores/{core}/versions/{version}/loaders` | view | loader 列表 |
| POST | `/instances/{id}/install` | plugins（读 view） | 安装核心 |
| GET | `/instances/{id}/plugins` | plugins.read | 插件列表 |
| POST | `/instances/{id}/plugins/{name}/enable` | plugins | 启用插件 |
| POST | `/instances/{id}/plugins/{name}/disable` | plugins | 禁用插件 |
| GET | `/modrinth/search`、`/modrinth/projects/{id}/versions` | view | Modrinth 搜索/版本 |
| POST | `/instances/{id}/modrinth/install` | plugins | 安装 Modrinth 项目 |
| GET | `/hangar/search`、`/hangar/projects/{slug}/versions` | view | Hangar |
| POST | `/instances/{id}/hangar/install` | plugins | 安装 Hangar 项目 |
| GET | `/spiget/search`、`/spiget/resources/{rid}/versions`、`/spiget/resources/{rid}/icon` | view | Spiget |
| POST | `/instances/{id}/spiget/install` | plugins | 安装 Spiget 资源 |

### 5.4 备份 / 世界

| 方法 | 路径 | 权限词 | 说明 |
|---|---|---|---|
| GET / POST | `/instances/{id}/backups` | backups.read / backups | 列表 / 创建 |
| DELETE | `/instances/{id}/backups/{backup_id}` | backups | 删除 |
| POST | `/instances/{id}/backups/{backup_id}/restore` | backups | 恢复（运行中 / 启动中 / 停止中拒绝；先做运行时观测与自动快照，快照失败取消恢复；staging→rename→失败回滚；实际验证见验收报告） |
| GET | `/instances/{id}/backups/{backup_id}/preview` | backups.read | 预览备份内容 |
| GET | `/instances/{id}/worlds` | backups.read | 世界列表 |
| POST | `/instances/{id}/worlds/{world}/reset` | backups | 重置（直接 `remove_dir_all`，无确认/备份） |
| POST | `/instances/{id}/worlds/{world}/export` | backups | 导出到 `data/exports/` |
| POST | `/instances/{id}/worlds/{world}/import` | backups | 导入 |
| GET | `/instances/{id}/worlds/{world}/download` | backups.read | 下载（支持 `?token=`） |
| POST | `/instances/{id}/worlds/{world}/upload` | backups | 上传 |

> 注：审计 D.3 把恢复写成 `POST /{id}/restore`、预览写成 `GET /{id}/preview`；当前代码实际路径是 `.../backups/{backup_id}/restore` 与 `.../backups/{backup_id}/preview`。

### 5.5 玩家 / RCON

| 方法 | 路径 | 权限词 | 说明 |
|---|---|---|---|
| GET | `/instances/{id}/players` | view | 在线玩家 |
| GET | `/instances/{id}/players/history` | view | 历史 |
| GET | `/instances/{id}/players/{name}/detail` | players.detail | 玩家详情 |
| POST | `/instances/{id}/players/{name}/{action}` | `players.kick`/`players.ban`/`players.pardon`/`players.op`/`players.deop`/`players.whitelist`；`gamemode`/`teleport`/`give`/`effect`/`kill`/`clear` 等归 `players` | 各类玩家操作；**后端 `player_action` 仅实现 kick/ban/pardon/op/deop/whitelist/unwhitelist**，其余动作请走 `/players/{name}/rcon` 或 `/rcon/exec` |
| POST | `/instances/{id}/players/{name}/rcon` | rcon | 发送完整玩家命令，如 `give Alex minecraft:stone 1`。目标玩家必须与路径一致，仍兼容 `op`、`gamemode survival` 等等待补上玩家名的前缀。 |
| POST | `/instances/{id}/rcon/exec` | rcon | 执行 RCON 命令 |
| GET | `/instances/{id}/rcon/status` | rcon | RCON 状态 |
| POST | `/instances/{id}/rcon/setup` | rcon.setup | 配置 RCON |

- 玩家名（URL 参数）已做白名单校验：1–16 位字母/数字/下划线；RCON 动作额外校验命令动词白名单并拒绝控制字符（`instance/registry.rs:2097`、`api/handlers/players.rs:199-230`）。

### 5.6 计划任务与机群

| 方法 | 路径 | 权限词 | 说明 |
|---|---|---|---|
| GET | `/schedules` | view | 计划任务列表 |
| POST / DELETE | `/schedules`、`/schedules/{id}` | automations | 创建时 `every_secs` 必须为 30–31622400 的整数，定时命令的 `command` 不能为空。创建/删除（失败按 60s 重试，连续 5 次自动停用并写 `schedule.disabled` 审计；健康状态仅进程内，无查询端点） |
| GET | `/fleet/summary` | view | 机群汇总 |
| POST | `/fleet/bulk` | stop（`delete` 另需 `settings`） | 批量 start / stop / restart / delete；`action=delete` 在 handler 内额外要求 `settings`，仅 `admin` / `superadmin` 可用 |

## 6. Unit / Job（`/system*`）

| 方法 | 路径 | 权限词 | 说明 |
|---|---|---|---|
| GET / POST | `/system/units` | view / settings | 列表 / 创建通用 Unit |
| GET / PUT / DELETE | `/system/units/{id}` | view / settings | 详情 / 更新（运行中禁改 spec）/ 删除 |
| GET | `/system/units/{id}/actions` | view | 动作定义 |
| POST | `/system/units/{id}/actions/{action}` | settings | 执行动作（process: `command`；container: `exec`） |
| GET | `/system/units/{id}/logs?tail=` | view | 控制台日志尾部（1–2000，默认 200） |
| POST | `/system/units/{id}/activate` | start | 置 desired=active 并启动 |
| POST | `/system/units/{id}/deactivate` | stop | 置 desired=inactive 并停止 |
| GET | `/system/unit-templates` | view | 内置模板 |
| GET | `/system/unit-drivers` | view | Driver schema |
| GET | `/system/jobs`、`/system/jobs/{id}` | view | Job 列表/详情（支持 `unit`、`state`、`limit`） |
| POST | `/system/jobs/{id}/cancel` | settings | 取消（best-effort） |

示例与语义见 [units.md](./units.md)。

## 7. 平台 / 运维 / 生态

| 方法 | 路径 | 权限词 | 说明 |
|---|---|---|---|
| GET / PUT | `/settings` | view / settings | 面板设置（名称/Webhook/QQ 等） |
| GET | `/audit` | view | 审计查询（`action`/`instance`/`actor`/`q`/`limit`/`offset`） |
| GET / POST | `/users` | users | 用户列表 / 创建 |
| PUT / DELETE | `/users/{id}` | users | 管理其他账号。当前账号由列表中的 `is_current` 标记，本人改密使用 `/auth/password` |
| GET / POST | `/nodes` | nodes / **nodes.manage** | 节点列表 / 添加 |
| DELETE | `/nodes/{id}` | nodes.manage | 删除节点 |
| GET | `/network` | netops.view | 全局网络信息 |
| GET / POST / DELETE | `/netops`、`/netops/{id}` | netops.view / netops.write | 规则管理 |
| POST | `/netops/kick`、`/netops/resync` | netops.write | 即时踢连接 / 重同步（Windows IPv6 不支持即时踢） |
| GET / POST / DELETE | `/automations`、`/automations/{id}` | view / automations | 自动化规则 |
| GET / POST / DELETE | `/bans`、`/bans/{id}` | players / players.ban / players.pardon | 封禁 |
| GET / POST | `/tickets` | players | 工单 |
| POST | `/tickets/{id}/claim`、`/approve`、`/reject` | players | 工单流转 |
| GET | `/player-actions` | players | 玩家操作记录 |
| GET | `/leaderboard` | players | 排行榜 |
| GET | `/profiles/{name}` | players | 玩家档案 |
| GET | `/tutorials/mine` | view | 我的教程进度 |
| POST | `/tutorials/{id}/progress` | settings（见 §4 注） | 上报进度（内存态，重启丢失） |
| POST | `/qqbot/test` | settings | QQ 通知测试（单向） |
| GET | `/events` | view | 面板事件列表 |
| GET | `/docker/status`、`/docker/images` | view | 容器引擎状态 |
| POST | `/docker/images/pull` | settings | 拉取镜像 |
| GET | `/java` | view | JRE 列表 |
| POST | `/java/install`、`/java/ensure` | settings | 安装/确保 JRE |
| DELETE | `/java/{id}` | settings | 删除 JRE |
| GET | `/extensions` | view | 扩展列表（从目录发现；**无安装端点**） |
| POST | `/extensions/reload` | settings | 重载插件 |
| PUT | `/extensions/{id}` | settings | 启用/禁用扩展 |
| ANY | `/ext/{plugin_id}`、`/ext/{plugin_id}/{*rest}` | view / settings | 插件 UI/API 反向代理 |

## 8. WebSocket

| 路径 | 用途 | 鉴权 |
|---|---|---|
| `/events/ws` | 面板事件流：实例状态、指标、下载进度、日志（取决于订阅事件） | Cookie / Bearer / `?token=` |
| `/instances/{id}/logs/ws` | 单实例控制台日志流；连接后先回填最近日志，再推增量 | Cookie / Bearer / `?token=` |
| `/agent/ws` | 节点 Agent 协议（Apply/Stop/Command、心跳） | 公开路由 + 节点 Token 协商 |

- `/events/ws` 推送 `InstanceEvent` JSON，`serde` 结构为 `{"type":"status_changed","instance_id":"...","status":"..."}`、`{"type":"log",...}`、`{"type":"metric",...}`、`{"type":"download_progress",...}`。
- `/instances/{id}/logs/ws` 先发 `LogLine` JSON，再发匹配该实例的日志事件。
- 断线重连由前端 `useLiveSocket` 负责（指数退避 + 重连后 REST 回填）；服务端不保留游标，重放靠日志缓冲。
- 节点协议版本在 `cocktail-shared/src/proto.rs`；seq/ack 未持久化（B-11，**未复核**）。

## 9. 机器 Token 与插件 Token 的权限差异

| 场景 | `COCKTAIL_API_TOKEN` | `COCKTAIL_PLUGIN_TOKEN` |
|---|---|---|
| 角色 | superadmin | `plugin` |
| CSRF | 跳过 | 跳过 |
| 可访问路径 | 全部 | `/instances*`、`/nodes`(只读)、`/events`(只读)、`/tutorials`、`/health` |
| 删除实例 | 可以 | 不可以（需 `settings`） |
| 用户/设置/审计/扩展 | 可以 | 403 |

调用示例：

```bash
# 机器 Token：无需 CSRF
curl -s -H "Authorization: Bearer $COCKTAIL_API_TOKEN" \
  http://127.0.0.1:11011/api/v1/fleet/summary

# 插件 Token：只能访问 instances/nodes/events/tutorials/health
curl -s -H "Authorization: Bearer $COCKTAIL_PLUGIN_TOKEN" \
  http://127.0.0.1:11011/api/v1/instances
```

## 10. 分页与限制

- 分页为**参数式**而非统一分页协议：审计 `limit`/`offset`；Job 列表 `unit`/`state`/`limit`（默认 50）；日志 `tail`（1–2000）。
- 无统一 `page`/`page_size`、无 `total` 包装，列表端点直接返回数组。
- 上传：multipart 字段名 `file`（或首个字段），上限 2 GiB；下载全量读入内存。
- 长动作（备份、恢复、安装）同步等待完成；Job 记录可轮询 `/system/jobs`。

## 11. 相关文档

- 认证与安全边界：[security.md](./security.md)
- Unit/Job 语义与示例：[units.md](./units.md)
- 架构与请求链路：[architecture.md](./architecture.md)
- 部署与排障：[operations.md](./operations.md)
