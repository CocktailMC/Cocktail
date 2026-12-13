# 文档最终事实复核（doc-final-check）

> 复核对象：`README.md`、`admin/README.md`、`docs/README.md`、`docs/development.md`、`docs/architecture.md`、`docs/operations.md`、`docs/security.md`、`docs/units.md`、`docs/api.md`、`项目方案.md`（共 10 个）。
> 基线：**当前工作树**（含未提交改动），快照时间 2026-12-13 21:55 (+08:00)。只读代码，未运行构建/测试。
> 结论口径：**错误** = 与当前代码矛盾；**过时** = 结论已被并发修复；**风险** = 事实无误但会误导；**无误** = 抽查与代码一致，作者不要改。
> 说明：行号是快照值；若文档刚被保存过，请以引文句定位。审计期间代码仍在被并行会话修改，若某条证据与最新代码不符，以代码为准。

## 0. 摘要

- 10 个文档整体质量高，路由/权限/环境变量/数据目录大部分与代码一致；`docs/api.md` 已吸收上一轮 8 处路由修正（备份恢复/预览路径、世界仅 GET、`/auth/logout|password` 默认 `settings`、`/agent/ws` 仅 GET、extensions 方法）。
- **必须修 11 条**（其中最大的一类是"玩家名校验已修复但文档仍写未修复/有缺陷"：4 处；其次是 B-15 已修复但 architecture.md 仍写未修：1 处；SSRF 应用范围 1 处；远端网络监控 1 处；环境变量全表缺项 1 处；Unit UI 定位 1 处；术语表 Unit 主数据 1 处；玩家 action 支持范围 1 处）。
- 建议修 8 条（不精确、可升级"待确认"、跨文档口径）。
- 明确"抽查无误" 40 项，作者**不要**改（详见 §3，避免误改正确内容）。
- **玩家名修复已确认**：`instance/registry.rs:2097` 定义 `validate_player_name()`，`player_action` 在 `registry.rs:2103` 调用；RCON 动作在 `handlers/players.rs:199` 校验名字、`:206-230` 有动词白名单与控制字符拒绝。README / security / api 三处旧结论必须改。

---

## 1. 必须修（按严重度）

| 文件:行 | 现文摘要 | 结论 | 建议替换文案（可直接粘贴） | 证据 |
|---|---|---|---|---|
| `README.md:59` | 玩家管理「有缺陷 … 玩家名路径参数校验不足」 | **过时（错）** | 「玩家管理 \| 有缺陷 \| kick / ban / op / 白名单 / RCON；玩家名已做白名单校验并拒绝控制字符；RCON 动作有动词白名单；仍非按 `rcon_capabilities` 强校验」 | `instance/registry.rs:2096-2103`；`api/handlers/players.rs:199-230` |
| `docs/security.md:108` | 上传限制表「玩家名（URL 参数）\| 未做白名单校验，可注入换行 \| **有缺陷**（A-11，未见修复）」 | **过时（错）** | 「玩家名（URL 参数）\| 白名单校验（长度/字符集）+ 拒绝控制字符；RCON 动作用动词白名单 \| 已实现」 | 同上 |
| `docs/security.md:146` | 风险表「玩家名注入 \| URL 参数未白名单校验 \| **有缺陷**（A-11）」 | **过时（错）** | 整行删除，或改为：「玩家名注入 \| 已加名校验 + 动词白名单 + 控制字符拒绝；RCON 动作白名单仍非按实例 capabilities 强制 \| 已缓解（残余风险：`players` 权限即可执行白名单内任意动词）」 | `api/handlers/players.rs:206-230` |
| `docs/api.md:151` | 「玩家名是 URL 参数且**未做白名单校验**，存在换行注入风险（A-11）」 | **过时（错）** | 「玩家名经 `validate_player_name` 校验（拒绝空白/控制字符/命令分隔符）；RCON 动作有动词白名单；调用方仍应按实例 `rcon_capabilities` 限制动作。」 | `instance/registry.rs:2097`、`handlers/players.rs:199-230` |
| `docs/architecture.md:124` | 「创建/PUT 时 `desired=active` **不会自动触发启动**（B-15，未复核修复）；需显式调用 `/activate`」 | **过时（错）**，且与 `docs/units.md:71` 自相矛盾 | 「创建/PUT 时 `desired=active` **会**触发 activate/deactivate Job（B-15 已修）；若激活失败，创建请求返回 502 `unit ... created but activation failed`。显式 `/activate` 仍可用。」 | `api/handlers/system.rs:293-307`（create）、`:373-390`（PUT）、`:297-303`（502） |
| `docs/security.md:121` | SSRF 守卫「应用于：Modrinth / Hangar / Spiget 资源地址校验、**更新检查**、崩溃 Webhook（util.rs）」 | **风险（不准确）**：更新检查自建 reqwest client，未走 egress 守卫 | 「应用于：Modrinth / Hangar / Spiget 资源地址校验（`instance/*.rs`）与崩溃 Webhook（`util.rs`）；**更新检查例外**：`handlers/release.rs` 自建 client，仅受全局超时约束，未做逐跳 egress 校验」 | `hardening.rs:159-260`；调用点 `util.rs:423`、`instance/{hangar,modrinth,spiget}.rs`；`api/handlers/release.rs:61-64` |
| `项目方案.md:37` | 多节点 Agent「无远端网络监控」 | **过时（错）**：agent 已上报 nics/rx/tx，cluster 存 NodeLive | 「`cluster.rs` 心跳与网络指标（nics/rx_bps/tx_bps）转发；无 seq/ack 持久化、agent 重启不接管运行中实例」 | `agent_runtime.rs:369-383`（构造 NicStat）；`cluster.rs:156-170,271-273`（NodeLive 存 rx/tx/nics）；`state.rs:17-29` |
| `docs/operations.md:117-152` | 标题「环境变量全表」 | **缺项**：缺代理与 WSL 变量 | 在表中补：「`ALL_PROXY` / `all_proxy` \| 系统环境 \| 代理自动检测（与 HTTPS_PROXY/HTTP_PROXY 同组，`http.rs::env_proxy_set`）」；「`WSL_DISTRO_NAME` / `WSL_INTEROP` \| 系统环境（WSL 自动设置） \| 平台探测标记 WSL（`platform.rs`），无需手动配置」 | `crates/cocktail-control/src/http.rs:101-112`、`cocktail-init/src/http.rs:96-100`；`platform.rs:177` |
| `README.md:65` | Unit 行「UI 为“Units / Job”**只读**控制台」 | **风险（不准确）**：页面可启动/停止/执行动作/取消 Job，只是无创建/编辑表单 | 「UI 为“Units / Job”控制台：列表/日志/模板只读查看，启动/停止（`start`/`stop`）、动作与 Job 取消（`settings`）可用；**无创建/编辑表单与依赖图**」 | `admin/src/UnitsPage.tsx:161-238`（activate/deactivate/action/cancel + 权限门 `mayStart/mayStop`）；`App.tsx:127` 路由 |
| `docs/README.md:70` | 术语表「Unit \| **主数据在 `units` 表**」 | **错误/自相矛盾**：与 units.md:25、architecture.md:122 冲突；当前 units 是 instances 投影 | 「Unit \| 通用被管对象：Minecraft 实例的**投影**（当前 `units` 是 `instances` 的只读投影），或 process / container 服务；P3b 前不要把 `units` 当主数据」 | `units.rs:162-405`（投影）；`docs/units.md:25`；`docs/architecture.md:122` |
| `docs/api.md:145` | 玩家动作行：`players.kick`…；「`gamemode`/`teleport`/`give`/`effect`/`kill`/`clear` 等归 `players`」 | **风险（误导）**：这些动作虽映射 `players` 权限，但 `instance::player_action` 只实现 7 种动作，其余返回 400 | 保留权限词说明，但补：「注意：`/players/{name}/{action}` 后端仅实现 `kick/ban/pardon/op/deop/whitelist/unwhitelist`；`gamemode`/`tp`/`give` 等请走 `/players/{name}/rcon` 或 `/rcon/exec`（RCON 动词白名单见 security.md）。」 | `instance/registry.rs:2104-2123`（action match 仅 7 种）；`handlers/players.rs:187-246`（rcon 路径） |

---

## 2. 建议修（不精确 / 可升级 / 跨文档）

| 文件:行 | 现文摘要 | 结论 | 建议替换文案 | 证据 |
|---|---|---|---|---|
| `docs/api.md:17`、`docs/security.md:39` | `?token=` 白名单含 `/backups/download` | **风险（死分支）**：`lib.rs` 白名单有该分支，但 `api/mod.rs` 无此路由 | 在列表后加注：「`/backups/download` 分支存在于 `query_token_allowed`，但当前无对应路由（死分支）；备份走 `/backups` 列表 + `/files/download` 或恢复。 | `lib.rs:1104`；`api/mod.rs` 无 backups/download |
| `docs/security.md:107` | 世界名校验「已实现（`handlers/worlds.rs`）」 | 行为**无误**，文件引用错 | 把出处改为「`instance/worlds.rs:56,72,101`」 | `instance/worlds.rs:56-57,72-73,101-102` |
| `docs/units.md:10` | 「其余 kind 可解析但无执行器」 | 基本准确，但创建时会被拒绝 | 「其余 kind 可被 `UnitKind::parse` 解析，但 `validate_spec` 只接受 `process↔service`、`container↔container` 组合，其他组合创建返回 400」 | `unit_driver.rs:183-212`；`cocktail-unit/src/unit_spec.rs:14-42` |
| `docs/operations.md:33-34,54` | 安装路径/数据目录「待确认」 | 可由 CI 断言升级为"已验证（CI）" | 「`/usr/bin/{cocktail-control,cocktail-init,cocktail-runtime}`、`/usr/share/cocktail/web/index.html` 由 `install-smoke.yml` 断言；`/var/lib/cocktail` 由安装冒烟的工作目录使用」 | `install-smoke.yml:38-66,91-105` |
| `README.md:177` | 「两组 UUID v4 拼接 token」 | 表述歧义：会话 token=2 个 UUID 拼接，CSRF=1 个 UUID | 「会话 token = 两个 UUIDv4 simple 拼接；CSRF token = 一个 UUIDv4 simple；CSRF token 存 localStorage」 | `auth.rs:165-171`；`admin/src/api.ts:547-561` |
| `README.md:174-181` | 安全表未提 SSRF/重定向守卫 | **建议**：`docs/security.md:115-123` 已记录，根 README 缺一行 | 在安全表加：「出站 HTTP \| 仅允许 https；拒绝私网/localhost/metadata；DNS 解析后再校验；重定向最多 8 跳且逐跳校验；更新检查与 JRE 下载为已知例外」 | `hardening.rs:159-260`；`http.rs:18-45`；`security.md` §9 |
| `README.md:248` | 「进程 Unit 的 Windows 路径问题已修复但**无独立回归测试证据**」 | **风险**：单元测试存在且 Windows CI 会跑 control 单测 | 「已修复；有 `unit_driver` 单测（路径安全化/日志路径），Windows CI 跑 `cargo test -p cocktail-control`，但无端到端 Windows Unit 启动断言」 | `unit_driver.rs` 测试（safe id/日志路径断言）；`checks.yml:23-33` |
| `项目方案.md:5,71` | 「基于 v0.1 (26Q3)」「main 无版本号无发布物」 | 已在文首加 2026-12 状态说明，可接受；若要更严谨 | 第 5 行改为「初稿基于 v0.1 (26Q3)；2026-12 复核见 §1 括注」；第 71 行框图属规划目标，保留但在图前加「（规划目标）」 | 项目方案.md:8-12 状态块；Cargo.toml:17 |

---

## 3. 抽查无误（作者不要改）

| 文件:行 | 断言 | 核对结果 | 证据 |
|---|---|---|---|
| `README.md:37` | Windows embedded + detached 禁用；CI `windows-latest` 单测 + zip 构建/健康探活 | **无误** | `runtime_host.rs:45-55`；`checks.yml:23-33`；`windows-smoke.yml:70-90,128-149` |
| `README.md:38` | Linux detached + systemd 双服务；aarch64 仅打包脚本支持（未实测） | **无误** | `runtime_host.rs`；`packaging/systemd/`；`package_linux.py:33-37,57-60`（ARCHES 含 aarch64） |
| `README.md:39` | Docker/Podman 容器路径未实测 | **无误** | 无容器引擎环境；评审一致 |
| `README.md:55` | TPS 依赖核心输出，Vanilla 常取不到 | **无误** | 审计 A-10 仍成立 |
| `README.md:56` | 上传下载全量内存缓冲、body 上限 2 GiB | **无误** | `api/mod.rs:8`（2 GiB）；`handlers/files.rs:84-98` |
| `README.md:57` | 世界重置直接删目录无确认；备份恢复 staging→rename→回滚；恢复前快照未验证 | **无误** | `instance/worlds.rs:55-65`；`cocktail-init/src/files.rs:483-544,860-880` |
| `README.md:58` | 计划任务失败吞错仍推进 next_run | **无误** | `instance/registry.rs:1908-1963` |
| `README.md:67` | TCP 5s 就绪探针；退避 2/4/8…上限 60s；attempts 进程内 | **无误** | `unit_driver.rs:321-342,408-460` |
| `README.md:68` | Job 13 态；默认 1800s；取消 best-effort | **无误** | `cocktail-unit/src/state.rs:12-99`；`jobs.rs:39-47,466-480` |
| `README.md:85` | admin 无用户管理、无节点增删、无 2FA 管理 | **无误** | `auth.rs:208-244`（无 users/nodes.manage/2fa.manage） |
| `README.md:92` | 节点离线 120s 回收；无 seq/ack、无心跳超时、agent 不 adopt | **无误**（seq/ack/adopt 未复核但静态一致） | `registry.rs:1111-1197`；`cluster.rs`；评审 B-11/B-18 |
| `README.md:166` | 20 张表；state.json 仅兼容快照；静态目录解析顺序 | **无误** | `db.rs` 20 个 `CREATE TABLE`；`state.rs:372-404`；`lib.rs:628-661` |
| `README.md:179` | CSPRNG + 自实现 ChaCha20-Poly1305 + master.key/salt | **无误** | `crypto.rs:175-440`；`secrets.rs:6-7,55-112` |
| `docs/api.md:21` | API JSON 8 MiB；上传 2 GiB | **无误** | `lib.rs:72`；`api/mod.rs:8,141` |
| `docs/api.md:33` | 502 = Unit 已创建但激活失败 | **无误** | `handlers/system.rs:297-303` |
| `docs/api.md:56-63` | `/auth/logout`、`PUT /auth/password`、`POST /tutorials/{id}/progress` 实际要求 `settings`（默认分支），审计记为 view 是错的 | **无误**（文档已正确暴露代码不一致） | `lib.rs:677-679`（只特判 `/auth/2fa`），`:828` 默认分支 |
| `docs/api.md:125-136` | 备份列表/创建/删除、`/backups/{backup_id}/restore`、`/preview`；世界仅 `GET /worlds` | **无误** | `api/mod.rs:156-167,263-283`（restore/preview 带 backup_id；worlds 仅 GET） |
| `docs/api.md:209-212` | extensions 无安装端点：GET /extensions + POST /reload + PUT /{id} | **无误** | `api/mod.rs:353-361` |
| `docs/api.md:46`、`:220` | `/agent/ws` 仅 GET | **无误** | `api/mod.rs:343` |
| `docs/units.md:71` | B-15 已修（create/PUT desired=active 触发 activate） | **无误** | `handlers/system.rs:293-307,373-390` |
| `docs/units.md:75` | restart 默认 on-failure、max_attempts 默认 3 | **无误** | `cocktail-unit/src/unit_spec.rs:108-123` |
| `docs/units.md:76` | Unit 日志 tail 1–2000 默认 200 | **无误** | `handlers/system.rs:519-522` |
| `docs/units.md:85-89` | deadline 1800s、取消 500ms 轮询、recover→cancelled/unknown | **无误** | `jobs.rs:378-385,466-480,727-780` |
| `docs/units.md:108` | 内置模板 4 个（code-server/python-http/nginx-docker/nginx-podman） | **无误** | `handlers/system.rs:185-236` |
| `docs/units.md:199` | Unit 审计事件名 | **无误** | `handlers/system.rs:283,367,420,446,481,494,542,561,586,605` |
| `docs/security.md:20` | Cookie `Max-Age=1036800`（12 天） | **无误** | `auth.rs:14`（12×24h）；`handlers/auth.rs:93-102` |
| `docs/security.md:71-73` | IP+用户名 5/600s→900s；令牌桶 5/0.2s；不信任 XFF | **无误** | `auth.rs:15-17,64-84`；`state.rs:129-131`；`handlers/auth.rs:195-196` |
| `docs/security.md:119` | SSRF：仅 https、拒私网/metadata/`.local`/`.internal`、拒 0x/纯数字、要求含 `.`；解析后再校验 | **无误** | `hardening.rs:159-260` |
| `docs/security.md:122` | 重定向最多 8 跳、逐跳 egress 校验 | **无误** | `http.rs:18-45` |
| `docs/security.md:123` | JRE/init 下载用 `limited(16)`、无逐跳校验 | **无误** | `cocktail-init/src/http.rs:34`、`cocktail-init/src/java.rs:81`（另 hangar/spiget 用 limited(10)） |
| `docs/security.md:138` | `hsts_header()` 存在但未接中间件 | **无误** | `hardening.rs:442`，仅测试引用（589-590） |
| `docs/operations.md:17` | 版本由发布流水线注入，本地固定 26.4.11-DP | **无误** | `Cargo.toml:17`；`package.json:4`；`cocktail_release.py:576-605` |
| `docs/operations.md:143-152` | runtime/socket/data/tutorials/docker/XDG/PATH/HOSTNAME/RUST_LOG 等默认值 | **无误** | `runtime_host.rs:62-84,238-268`；`instance/files.rs:19-37`；`tutorial_api.rs:47`；`runtime.rs:643` |
| `docs/development.md:9` | 无 `rust-toolchain.toml`；未声明最低版本 | **无误** | `rust-toolchain.toml` 不存在 |
| `docs/development.md:11-12` | Python 3.11+（tomllib）；nfpm 2.41.3 | **无误** | `package_linux.py:5,23-25,31,47-48` |
| `docs/development.md:75` | windows-smoke 触发路径与内容 | **无误** | `windows-smoke.yml:3-14,70-90,128-149` |
| `docs/development.md:101` | zip 内容：control/init、可选 runtime/agent、web、env.example、Start-Cocktail.cmd、README.txt | **无误** | `package-windows.ps1:45-73` |
| `docs/development.md:119` | vite 注入 `__APP_VERSION__` 与 `git describe --tags --always` | **无误** | `admin/vite.config.ts:13,26-27` |
| `admin/README.md:49` | `main.tsx`：createRoot+StrictMode+ErrorBoundary；生产注册 SW | **无误** | `admin/src/main.tsx:1-16,70-76` |
| `admin/README.md:95` | Units 页无前端权限词，后端按 view/settings | **无误** | `UnitsPage.tsx:235-238` 用 `can('start'/'stop'/'settings')` |
| `admin/README.md:115` | 会话 token 在 HttpOnly Cookie；CSRF/权限/过期/登录标记在 localStorage | **无误** | `handlers/auth.rs:91-122`；`admin/src/api.ts:542-594` |
| `docs/README.md:23` | 审计是快照、行号会漂移 | **无误** | 本文件同样适用 |

---

## 4. 跨文档一致性检查

| 主题 | 冲突 | 处理 |
|---|---|---|
| B-15（desired=active） | `architecture.md:124` 写"不会触发"（错） vs `units.md:71` 写"已修，会触发"（对） | 按 §1 修 `architecture.md:124` |
| Unit 主数据 | `docs/README.md:70` 写"主数据在 units 表"（错） vs `units.md:25`/`architecture.md:122` 写"instances 投影"（对） | 按 §1 修术语表 |
| 玩家名校验 | README:59 / security:108,146 / api:151 写"未校验"（错） vs 代码已修 | 按 §1 四处统一改口径 |
| 备份恢复路径 | `api.md` 已正确（带 backup_id）；`operations.md:190` 用通配 `backups*`，不冲突 | 无需改 |
| 权限词 | security.md 权限词清单与 `required_perm`/`permissions()` 一致；README:85 与 auth.rs 一致 | 无需改 |
| 版本号 | README:9/29、operations:17、development:118-123 口径一致 | 无需改 |
| 环境变量 | operations.md 是唯一"全表"，缺 ALL_PROXY/WSL_*；其余文档引用变量名均正确 | 按 §1 补 2 行 |
| 链接/索引 | docs/README 9 个索引目标均存在；README 文档索引 9 条均存在 | 无需改 |

---

## 5. 项目方案.md 专项

- **已修**：文首新增 2026-12 状态说明（`:8-12`），§1 现状评估已改为"五档内置 RBAC + 2FA + 机器 Token 分离"（`:40`）、"自定义角色/API Key 未接线"（`:56`）、备份/可观测性指向 `experimental/`（`:39,42`），与代码一致。
- **仍须改**：`:37` "无远端网络监控"（见 §1，agent 已上报 nics/rx/tx）。
- **可保留**：`:5` "基于 v0.1 (26Q3)"、`:71` "无版本号无发布物"属商业/发行规划语境，已被文首状态块覆盖；若严格化按 §2 建议加括注。
- **未再发现**与当前代码相反的能力断言（"无 RBAC/单一 super-admin"已修正）。

---

## 6. 复核边界/未验证（不得据此改文档）

1. 未运行 `cargo test`/`npm build`，CI 绿/红状态未验证（文档已如此标注，正确）。
2. 容器路径（attach stdin、stop+remove、podman、workdir）未实测；文档写"未实测/未验证"正确。
3. 备份"恢复前自动快照"未逐行确认；文档写"未验证"正确。
4. `instance::player_action` 与 `rcon_capabilities` 的强校验差异：已确认 action match 仅 7 种，但未运行端到端请求验证 400 文案。
5. Windows 密钥 ACL、JRE 下载逐跳校验的实际风险未实测（文档标"未验证"正确）。
6. 审计期间代码仍在变更；若修复合并后再复核一次 §1 前 6 条。

---

_产出：`.review/doc-final-check.md`（本文件）。只读代码，未改任何文档。_
