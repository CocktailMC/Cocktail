# Cocktail 安全模型

首次部署接口允许在创建管理员前配置数据库。部署时先限制控制面的可访问范围，完成初始化后再向其他用户开放。远程提交数据库地址和密码时使用 HTTPS 或受信任的加密隧道。

## 1. 威胁模型与前提

- 控制面通过明文 HTTP 提供管理端。直接启动、安装器和新安装的 Linux 软件包均默认监听 `127.0.0.1:11011`。升级时请核对已有的 `COCKTAIL_BIND`。对外部署建议保持回环监听并使用 TLS 反向代理。
- 控制面与节点 Agent、插件宿主、通用 Unit 同机或互信网络内运行；插件与 Unit 能执行本机命令，属于**高信任边界内**。
- 同一部署的账号、实例与插件共用控制面。角色权限适用于单一管理域，独立租户应分别部署。

## 2. 认证与会话

### 2.1 会话 Cookie

登录成功后由后端下发 `Set-Cookie`（`api/handlers/auth.rs`）：

```text
cocktail_token=<token>; Path=/; HttpOnly; SameSite=Strict; Max-Age=1036800[; Secure]
```

- `HttpOnly`：JS 无法读取；`SameSite=Strict`：跨站请求不携带。
- `Secure` **不自动加**：只有设置 `COCKTAIL_COOKIE_SECURE=1/true/yes/on` 时才追加（HTTPS 部署必须开）。
- 会话 TTL = `SESSION_TTL_HOURS` = 12 天（`auth.rs`）；服务端在 `sessions` 表校验 token 与过期时间。
- 会话 token = 两个 UUIDv4 simple 拼接；CSRF token = 一个 UUIDv4 simple。

### 2.2 CSRF

- 写请求（非 GET/HEAD/OPTIONS）必须带 `X-Cocktail-CSRF`，值与登录响应中的 `csrf_token` 一致；机器 Token 豁免。
- 前端将 CSRF 令牌、权限快照与过期时间存入 localStorage。浏览器仅使用同源 Cookie 认证，不保留登录响应中的会话令牌。登录响应仍向脚本提供 JSON 令牌。控制面对 API 响应设置 `Cache-Control: no-store`。

### 2.3 其他凭据入口

| 方式 | 适用 | 说明 |
|---|---|---|
| Cookie | 浏览器 | 默认，配合 CSRF 头 |
| `Authorization: Bearer <token>` | 脚本/机器 | 会话 token 或机器 Token |
| `?token=` 查询参数 | 下载与 WS | **只允许 GET/HEAD**，且路径白名单：`/files/download`、`/worlds/download`、`/backups/download`（当前无对应路由）、`/logs/ws`、`/events/ws` |

管理端下载和 WebSocket 地址不携带令牌。控制面 HTTP 请求日志只记录方法和路由模板。旧客户端使用 `?token=` 时，令牌仍可能进入反向代理日志或浏览器历史。

## 3. 角色与权限

五档角色 + 一个特殊角色，映射在 `auth.rs::permissions()`；`can()` 对 `superadmin` 直通，未知角色仅 `view`（fail-closed）。

| 角色 | 主要能力 | 明确没有 |
|---|---|---|
| `observer` | 只读（`view`） | 一切写操作 |
| `support` | 启停、控制台、日志、玩家管理、RCON、备份、`netops.view` | `netops.write`、文件写、插件、用户、节点管理 |
| `developer` | 控制台、文件读写、插件、启停、RCON、备份只读 | 玩家管理（`players*`）、设置、节点、用户 |
| `admin` | 实例全量（含 `instances.manage`）、玩家全量、网络读写、`nodes` 只读、设置、自动化 | `users`、`nodes.manage`、`2fa.manage` |
| `superadmin` | 全部权限 | — |
| `plugin` | 受限：`/instances*` 全量、`/nodes` 只读、`/events` 只读、`/tutorials`、`/health`；可创建/更新实例（GameOps 需要），删除实例仍需 `settings` | 其余路径 403（`plugin_path_forbidden`） |

- 权限词按路由计算（`lib.rs::required_perm`），常见词：`view`、`start`、`stop`、`console`、`files.read/write`、`plugins(.read/.install)`、`players(.detail/.kick/.ban/.pardon/.op/.deop/.whitelist/...)`、`rcon(.setup)`、`backups(.read)`、`settings`、`instances.manage`、`automations`、`netops.view/write`、`nodes(.manage)`、`users`、`2fa.manage`。
- **批量删除需要 `settings`**：`POST /api/v1/fleet/bulk` 的 `action=delete` 在 handler 内额外检查 `settings`（与 `DELETE /instances/{id}` 一致），因此只有 `admin` / `superadmin` 可以批量删除；`start` / `stop` / `restart` 仍按 `stop` 权限（`support` 等可启停）。中间件对 `/fleet/bulk` 只查 `stop`，删除权限由 handler 补齐。
- 管理员修改角色或重置密码时，同时撤销目标账号的旧会话。命令行重置密码也会撤销旧会话。本人改密成功后获得新会话。任何一步写入失败都会回滚对应事务。
- 所有已登录用户均可退出本人的会话和修改本人密码。退出时若数据库无法撤销会话，服务端返回 503，管理端提示重试。
- 注意：`admin` 没有 `nodes.manage`，不能增删节点；`support` 没有 `netops.write`；`developer` 没有玩家类权限。

## 4. 两步验证（TOTP）

- 启用或关闭两步验证时，控制面同时撤销该账号其他设备的会话。当前浏览器保留登录状态，其他设备须重新登录。
- RFC 6238 TOTP，验证窗 ±1 步；比较用恒定时间函数 `ct_eq`。
- 端点：`/auth/2fa/setup`、`/auth/2fa/verify`、`/auth/2fa/status`、`/auth/2fa/disable`；写操作需 `2fa.manage`（`superadmin` 才有）。
- 关闭 2FA 需要**密码 + 当前 TOTP**，失败写审计（修复了"被劫持会话可直接关 2FA"的 D-02）。
- **已启用 2FA 时不能重新绑定**：`POST /auth/2fa/setup` 在 2FA 已启用时返回 400；重新绑定须先关闭 2FA（密码 + 当前 TOTP）再 setup，避免被劫持会话静默换绑认证器。旧密钥在重新绑定前保持有效。
- **无恢复码**：恢复码机制在 `experimental/`，未接线；丢失 TOTP 设备需在 DB 层重置。

## 5. 登录限流与锁定

| 机制 | 参数 | 说明 |
|---|---|---|
| 失败锁定 | 同一 **IP+用户名** 5 次失败 / 600s → 锁定 900s | 内存态；重启清零；多实例不共享 |
| 账号锁定 | 按已有用户名累计，忽略大小写 | `login_attempts` 表保存失败窗口和锁定到期时间，成功登录后清除。未知用户名不新增锁定记录 |
| 登录密码验证 | 每个控制面最多同时执行 4 次 | 使用独立的阻塞任务执行，达到上限返回 429，建议 2 秒后重试 |
| 令牌桶 | 容量 5、回填 0.2/s | 按 TCP 对端 IP 和用户名组合限速 |
| 客户端 IP | 取 TCP 对端（`ConnectInfo`） | **不信任** `X-Forwarded-For`，反代后所有请求看起来同 IP |

- 失败表容量 4096，淘汰只清未锁定项，避免"洪水解除已锁定账号"。
- 审计：登录成功/失败/2FA 失败均写 `auth.*` 审计事件。
- 经反代访问时，多个客户端可能共用对端地址。若需按客户端分别限速，可在反代层配置。

## 6. 密码与加密

外部数据库连接配置加密存放在 `database.json`，密钥为同目录的 `.database.key`。能同时读取两个文件的账号可以还原连接信息。限制服务账号和备份目录的访问权限，排障时不要粘贴完整连接地址。`master.key` 与 `.database.key` 用途不同，恢复时分别核对。

- 密码哈希：`argon2::Argon2::default()`（Argon2id 默认参数）+ `SaltString::generate(OsRng)` 随机盐。
- 密码策略：至少 8 个**字符**、字节长度 ≤128；用户名 3–32，仅字母数字 `_` `-`。
- 字段加密：`enc:v1:` 前缀密文，算法为**自实现** ChaCha20（20 轮）/ Poly1305 / HKDF / SHA-256（`crypto.rs`，含 RFC 测试向量，**未经第三方审计**）。
- 主密钥 `data/master.key`：`COCKTAIL_MASTER_KEY`（32 字节 hex 或 passphrase）→ 文件 → 首次启动随机生成；passphrase 模式另生成 `data/master.salt`。
- 已知风险：密钥文件权限仅 Unix 设 0600，Windows 无 ACL 处理（`仍存在`，**未验证**实际可读性）；自实现密码学（D-04 `仍存在`）。

## 7. 两类机器 Token 的边界

| 维度 | `COCKTAIL_API_TOKEN` | `COCKTAIL_PLUGIN_TOKEN` / `data/.plugin-token` |
|---|---|---|
| 角色 | 取管理员表中 superadmin 的角色 | 固定 `plugin` |
| 权限 | 等同超管，`can()` 直通 | 受限权限词 + 路径白名单 |
| CSRF | 豁免 | 豁免（机器） |
| 可达路径 | 全部 API | 仅 `/instances*`、`/nodes`(只读)、`/events`(只读)、`/tutorials`、`/health` |
| 泄漏影响 | 完全接管 | 可读文件/env、可启停实例、可装插件；不可改用户/设置/审计 |

- 审计：`COCKTAIL_API_TOKEN` 命中时 actor 记为 `machine`，插件 Token 记为 `plugin`。
- 插件必须列入[签名发布清单](signing.md)。插件 Token 仍能读实例文件与进程环境（含可能存在的敏感变量），签名前应审查插件权限。

## 8. 上传限制与路径安全

| 场景 | 限制 | 状态 |
|---|---|---|
| API JSON 请求体 | 登录 4 KiB，初始化与首次数据库检测 64 KiB，其他接口默认 8 MiB | 已实现 |
| 文件上传（multipart） | 2 GiB（`UPLOAD_BODY_BYTES`），**全量读入内存** | 已实现，有 OOM 风险（A-20 未见修复） |
| 文件下载 | 全量读入内存后返回 | 同上 |
| 世界名校验 | 拒绝含 `..`、`/`、`\` 的世界名 | 已实现（`instance/worlds.rs:56,72,101`） |
| 备份 ID | 必须是 `data/backups/<instance_id>/` 下的单层文件名；拒绝 `..` 与路径分隔符；备份 / 恢复 / 删除 / 预览一律返回 400 `非法备份名` | 已实现（AT-D 修复） |
| 玩家名（URL 参数） | 1–16 位字母/数字/下划线；RCON 命令动词白名单 + 拒绝控制字符 | 已实现（A-11 已修复，`instance/registry.rs:2097`、`api/handlers/players.rs:199-230`） |
| 玩家操作原因 | 有换行/长度清理 | 已实现 |
| 实例文件路径 | 相对实例目录解析（`instance/files.rs`），未见统一 canonicalize 校验 | **未验证** |

- 上传落盘前先写 `data/tmp/imports/` 等临时区，再由运行时移动；跨平台路径分隔符差异可能触发误判（审计未逐项验证）。
- 通用 Unit 的 `workdir` 由控制面拼接：默认 `data/units/<safe_id>`，id 经 `safe_instance_id` 过滤（仅 `[A-Za-z0-9._-]`）。

## 9. SSRF 与重定向防护

出站 HTTP 有统一守卫（`hardening.rs`，本轮代码中已存在，审计正文未单列）：

- `external_url_allowed(raw)`：仅允许 `https://`；拒绝 `localhost`、`metadata`、`metadata.google.internal`、`.local`、`.internal`、私有/回环/链路本地/未指定地址、十六进制或纯数字主机名；要求主机名含 `.`。
- `external_url_allowed_resolved(raw)`：额外做 DNS 解析，任一解析结果为私网/回环即拒绝（防 DNS rebinding）。
- 应用于：Modrinth / Hangar / Spiget 资源地址校验（`instance/*.rs`）与崩溃 Webhook（`util.rs`）；**更新检查例外**：`handlers/release.rs` 自建 client，仅受全局超时约束，未做逐跳 egress 校验。
- 已知例外：JRE 下载（`cocktail-init`）用 `redirect::Policy::limited(16)`，未见逐跳 egress 校验（**静态可见，未验证风险**）；hangar/spiget 下载用 `limited(10)`。
- 重定向：全局客户端用自定义策略，最多 8 跳，且**每一跳都重新做 egress 校验**；被拒跳停止并告警。
- 例外/残余：JRE 下载路径自建客户端用 `redirect::Policy::limited(16)`，未见逐跳 egress 校验（**静态可见，未验证风险**）。

## 10. 审计日志

- 双写：数据库 `audit_log`（主查询） + `data/audit.jsonl`（兼容追加）；启动时把旧 jsonl 迁入当前数据库 并改名 `.migrated`。
- 查询：`GET /api/v1/audit`，支持 `action` / `instance` / `actor` / `q` / `limit` / `offset` 过滤。
- 覆盖：实例、Unit、世界、用户、玩家、计划任务等主要写操作（`registry.rs` 40 处、`system.rs` 10 处）；**未做"每条写路由必审计"的穷举验证**。
- actor 来源：会话用户名或 `machine` / `plugin`；同一请求上下文通过 task-local 传递。

## 11. 已知安全边界与风险

| 项 | 现状 | 判定 |
|---|---|---|
| 控制面监听地址 | 默认仅本机，显式非回环地址启动时告警，配置格式错误时停止启动 | 升级时核对旧配置（D-07） |
| 无内置 TLS | 需自建 Caddy/Nginx 反代 | 设计如此 |
| 无 HSTS | `hardening.rs` 有 `hsts_header()` 辅助函数，但**未接入响应头中间件** | 静态可见（未验证是否他处使用） |
| 安全响应头 | CSP、X-Frame-Options: DENY、nosniff、Referrer-Policy、Permissions-Policy、COOP/CORP 等由中间件统一注入 | 已实现（`hardening.rs::security_headers`） |
| Cookie `Secure` | 需 `COCKTAIL_COOKIE_SECURE=1` | 可配置 |
| Token 走 URL | 下载/WS 白名单允许 `?token=` | **仍存在**（D-08） |
| 组件签名 | 四个程序、管理端和随包插件整包验签，插件仍有文件和环境读取权限 | 强制启用 |
| Windows 密钥 ACL | 仅 Unix 0600 | **仍存在**（D-18，**未验证**实际影响） |
| 自实现密码学 | ChaCha20/Poly1305/SHA-256/HKDF 手写 | **仍存在**（D-04） |
| 登录限流 | 内存中的 IP 组合计数会随进程重启清空，数据库中的账号锁定仍有效 | 排障时同时检查两层限制 |
| 审计/日志注入 | 玩家名与操作原因已清洗/白名单校验（A-11 已修复） | 已修复 |
| 计划任务失败处理 | 60s 重试、连续 5 次自动停用并写 `schedule.disabled` 审计；连续失败次数保存在数据库 control_state 中 | 已修复（A-04） |
| 上传/下载内存缓冲 | 大文件 OOM 面 | **有缺陷**（A-20） |
| 审计覆盖 | 未做全路由穷举 | **未验证** |
| 插件宿主 token 缺失 fail-open | .NET 宿主侧本轮未读 | **未验证**（D-11） |

## 12. 部署加固清单

1. `COCKTAIL_BIND=127.0.0.1:11011`，前置 TLS 反代（Caddy/Nginx），启用 `COCKTAIL_COOKIE_SECURE=1`。
2. 反代只暴露必要端口，不透传未过滤的 `X-Forwarded-*` 到登录限流逻辑（应用本身不信任）。
3. 设置强 superadmin 密码并立即开启 2FA；日常使用 admin/developer 等低权限账号。
4. `data/` 权限收紧（Unix 0700/0600），Windows 用 NTFS ACL；离线保存 `master.key`。
5. 只部署可信插件与 Unit；不给插件 `COCKTAIL_API_TOKEN`。
6. 定期导出 `audit_log` 并异地保存；对 `auth.login_failed`、`user.*`、`instance.*` 设置巡检。
7. 升级前备份 `data/`，升级后核对 `/api/v1/health` 与安全响应头。

## 13. 相关文档

- 认证头与端点：[api.md](./api.md)
- 部署与权限要求：[operations.md](./operations.md)
- 架构与进程信任边界：[architecture.md](./architecture.md)
