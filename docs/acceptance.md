# AT-D 验收计划与矩阵

> 阶段：**AT-D**（Developer Acceptance Testing / 开发者验收测试）
> 目标版本：`26Q4.08.AT-D.01`（工作树 semver `26.4.8-AT-D-01`）
> 上一公开版本：`v26Q4.07.DT.01`
> 计划日期：2026-12-17；**最终 Windows 验收完成：2026-12-18**
> 批准：维护者 2026-12-17 指令（开始 feature freeze 并进入 AT-D）；**AT-D 尚未发布**，tag / GitHub Release 需维护者在 Actions 手动创建。
> 范围依据：[feature-freeze.md](./feature-freeze.md)

本文是**验收计划与检查矩阵**：定义检查项、预期行为、验证方法、证据位置与平台差异。**实际执行结果、缺陷与结论只在 [acceptance-report.md](./acceptance-report.md) 中记录**，本文不复制运行结果。Windows 最终复跑为 **33 PASS / 0 FAIL / 24 SKIP，277/277 checks**（2026-12-18）；验收代码提交 `039b9de` 已推送，CI `DT release` run 50211366134（checks 全绿、自动规划不发布）与 `E2E verify` run 50211366075 均 success。矩阵中的“Windows 状态”列保持计划口径或“见报告”，逐 case 的最终状态、证据与未决项以验收报告为准。

## 1. 目的与范围

AT-D 验证冻结范围内的功能是否按设计目标正确实现，重点（来自组织规范 [versioning.md](https://github.com/CocktailMC/docs/blob/main/versioning.md)）：

- 功能完整性、API 行为、数据结构、权限模型、关键业务流程；
- 安装、升级、迁移；
- Windows / Linux 平台差异。

验收对象是 [feature-freeze.md](./feature-freeze.md) §2 的冻结范围；§3 的延期项（P3b、多节点加固、Docker / Podman 全量验证、`experimental/` 模块、SSO / RBAC 扩展、S3 / WebDAV、HA、自动升级等）不作为 AT-D 通过条件，并在 §15 作为已接受限制记录。

**环境边界（必须如实反映，不得越过证据下结论）**：

- 本环境**只有 Windows**，没有 Docker / Podman，没有真实 Minecraft JRE / 服务端下载。
- Linux 没有本地实机验证；CI 的 `ubuntu-latest` 单测与工作流定义只能作为 CI 覆盖，不写成“Linux 本地已验证”。
- 交付物是可复用脚本与报告（Windows）：`scripts/acceptance_atd.py`（或 `.ps1` + 薄包装，QA 所有）；文档 owner 不改脚本，QA 不改产品代码。

## 2. 状态与证据口径

| 维度 | 取值 | 含义 |
|:---|:---|:---|
| 方法 | 自动 | 脚本 / 单元测试 / API 调用 / CI 工作流 |
|  | 手工 | 浏览器或人工交互步骤 |
|  | 静态 | 代码、配置、路由、文档审查；**不算运行验证** |
| Windows 本机 | `见报告` | 结果（verified / failed / skipped + 证据）在报告对应 case；本文不复述。最终复跑：33 PASS / 0 FAIL / 24 SKIP |
|  | `见报告（最终结果）` | 同上；2026-12-18 最终复跑已完成 |
|  | `未纳入本机运行` | 本轮 Windows 验收脚本 / 环境不覆盖，原因见行内说明；不是“通过” |
| Linux | `CI 覆盖（本轮未本地执行）` | 同一测试由 `.github/workflows/checks.yml` 在 ubuntu 上运行；本环境未实际执行，不声称本地通过 |
|  | `未本地验证` | 只有脚本 / 工作流定义或文档；本环境无法执行 |
|  | `未验证（无 Docker/Podman）` | 容器路径缺环境，延期至 BT-D |
|  | `不适用` | 平台专属项 |

**证据位置**：`报告 ACC-XXX-NN` 指 [acceptance-report.md](./acceptance-report.md) 中同名 case 的请求 / 响应 / 命令输出 / 截图或工件路径。测试与脚本来源：`crates/cocktail-control`、`crates/cocktail-init` 等的单元 / 集成测试；`scripts/acceptance_atd.py`；CI 工作流 `.github/workflows/checks.yml`、`install-smoke.yml`、`windows-smoke.yml`、`e2e-verify.yml`。

## 3. 环境与基线

| ID | 检查项 | 预期行为 | 方法 | 证据 / 结果位置 | Windows 本机 | Linux |
|:---|:---|:---|:---|:---|:---|:---|
| ACC-ENV-01 | 工作树 / 提交基线 | 验收基线为进入 AT-D 时的工作树（含 release-version 与 AT-D 修复提交）；记录 commit、日期、Windows 版本、Rust / Node 版本、是否无 Docker；代码改动均可追溯到 AT-D 修复，无未声明功能变更 | 自动 + 静态 | 报告 `ACC-ENV-01`；`git status` / `git log` | 见报告（最终结果） | CI 同一提交 |
| ACC-ENV-02 | 基线检查 | `cargo fmt --all -- --check`、`cargo clippy -p cocktail-control -p cocktail-init -p cocktail-shared -p cocktail-unit --all-targets`、四包 `cargo test`、4 个 WASM 插件构建、`admin` 的 `npm ci && npm run lint && npm run build` 全部执行并记录结果（含失败） | 自动 | 报告 `ACC-ENV-02`；工作流 `.github/workflows/checks.yml` | 见报告（最终结果） | CI 覆盖（本轮未本地执行） |
| ACC-ENV-03 | 版本源一致 | `Cargo.toml` workspace version、`Cargo.lock`、`admin/package.json`、`admin/package-lock.json` 根版本一致为 `26.4.8-AT-D-01`；`/health` 映射为 `26Q4.08.AT-D.01`；发布脚本 `set-version` 不再丢 minor、不做不符合 semver 的写入（参考 `scripts/release/test_cocktail_release.py`） | 自动 | 报告 `ACC-ENV-03`；`cargo test` / `python3 scripts/release/test_cocktail_release.py` | 见报告（最终结果） | 脚本单测可在 Linux CI 执行 |

## 4. 身份、版本与静态站点

| ID | 检查项 | 预期行为 | 方法 | 证据 / 结果位置 | Windows 本机 | Linux |
|:---|:---|:---|:---|:---|:---|:---|
| ACC-ID-01 | `/api/v1/health` 身份 | 新鲜数据目录下：`version` = `26Q4.08.AT-D.01`，`release` = `26Q4`，`status` = `ok`，`setup_required` = `true`；包含平台 / 构建信息；无 `DP` 残留 | 自动（API） | 报告 `ACC-ID-01`；`crates/cocktail-control/src/api/handlers/health.rs` 测试 | 见报告（最终结果） | CI ubuntu 单测覆盖（本轮未本地执行） |
| ACC-ID-02 | 管理端静态站点 | `/` 返回管理端 `index.html`；`/manifest.webmanifest`、`/sw.js`、`/tutorials`、图标等资源可访问；`COCKTAIL_WEB_ROOT` 解析顺序符合 `operations.md` | 自动（HTTP） | 报告 `ACC-ID-02` | 见报告（最终结果） | CI 构建 + 安装冒烟设计覆盖 |
| ACC-ID-03 | 管理端版本展示 | About 页 / 版本徽标显示产品版本 `26Q4.08.AT-D.01`（或等价格式），不把未格式化 semver `26.4.8-AT-D-01` 当作产品版本；不显示旧的 DP 版本 | 手工 / 自动（页面 / 构建产物） | 报告 `ACC-ID-03`；`admin/src/AboutPage.tsx`、`VersionBadge.tsx` | 见报告 | 前端 lint / build 在 CI 覆盖 |
| ACC-ID-04 | 版本解析与排序 | `release_check` 正确解析 `AT-D` / `BT-D` / `RC-D`、minor ID、零填充 major，并能由 semver 输入映射到产品版本；排序符合 `DT → DP → AT-D → AT → ...` | 自动（单测） | 报告 `ACC-ID-04`；`crates/cocktail-control/src/release_check.rs` 测试 | 见报告 | CI ubuntu 单测覆盖 |

## 5. 认证、会话、RBAC 与 2FA

| ID | 检查项 | 预期行为 | 方法 | 证据 / 结果位置 | Windows 本机 | Linux |
|:---|:---|:---|:---|:---|:---|:---|
| ACC-AUTH-01 | 首次 setup | 未初始化时 `POST /setup` 创建最高管理员（superadmin）；成功后 `setup_required=false`；再次 setup 返回 409；弱密码被拒绝 | 自动（API） | 报告 `ACC-AUTH-01` | 见报告（最终结果） | CI 单测覆盖 |
| ACC-AUTH-02 | 登录与会话 | 正确凭据登录成功，下发 `cocktail_token` Cookie（`HttpOnly`、`SameSite=Strict`，`COCKTAIL_COOKIE_SECURE=1` 时带 `Secure`）；`GET /auth/me` 返回用户、角色、权限、CSRF；错误凭据 401；同一 IP + 用户名连续失败触发限流 429 | 自动（API） | 报告 `ACC-AUTH-02` | 见报告（最终结果） | CI 单测覆盖 |
| ACC-AUTH-03 | CSRF | 非机器写请求缺少 / 错误 `X-Cocktail-CSRF` 返回 403；带正确 CSRF 成功；机器 Token 豁免 CSRF | 自动（API） | 报告 `ACC-AUTH-03` | 见报告（最终结果） | CI 单测覆盖 |
| ACC-AUTH-04 | 登出与鉴权门 | `POST /auth/logout` 清会话并清 Cookie；之后用旧 Cookie 访问受保护接口返回 401；未认证访问受保护接口 401 | 自动（API） | 报告 `ACC-AUTH-04` | 见报告（最终结果） | CI 单测覆盖 |
| ACC-AUTH-05 | 2FA | `/auth/2fa/setup` → `verify` → `status` 流程可用；关闭 2FA 必须同时提供密码与有效 TOTP，缺少任一失败；2FA 已启用时再次 `setup` 返回 400，重新绑定必须先关闭（密码 + 当前 TOTP）；TOTP 校验使用 RFC 6238 测试向量并通过（含此前“恒失败”回归） | 自动（单测 / API） | 报告 `ACC-AUTH-05`；`crates/cocktail-control/src/totp.rs` 测试、`handlers/auth.rs` 测试 | 见报告（单测；本机脚本未必覆盖） | CI ubuntu 单测覆盖 |
| ACC-AUTH-06 | 机器 Token | `COCKTAIL_API_TOKEN` 命中即为 owner 级身份并跳过 CSRF，可访问管理面；未带 / 错误 Token 401 | 自动（API / 单测） | 报告 `ACC-AUTH-06` | 见报告 | CI 单测覆盖 |
| ACC-RBAC-01 | RBAC 与负向权限 | 五档角色 + 受限 `plugin` 角色；未知角色回退 `view`；低权限（如 `view` / `observer`）写操作返回 403 且带 `code: forbidden` / `required`；`admin` 无用户管理、节点增删、2FA 管理；`POST /fleet/bulk` 的 `action=delete` 额外要求 `settings`（仅 `admin` / `superadmin`，`support` / `developer` 被拒绝），`start` / `stop` / `restart` 仍要求 `stop`；角色变更需重新登录后生效 | 自动（API） | 报告 `ACC-RBAC-01` | 见报告（最终结果）（至少一个负向用例，见任务要求） | CI ubuntu 单测 / `scripts/rbac_matrix.sh`（工作流定义，未本地执行） |
| ACC-RBAC-02 | 插件 Token 白名单 | 插件 Token 仅可访问白名单路径（`/instances*`、`/nodes` 只读、`/events` 只读、`/tutorials`、`/health`）；管理面返回 403 `plugin_path_forbidden`；不是 owner 级 | 自动（单测 / API） | 报告 `ACC-RBAC-02` | 见报告（单测） | CI 单测覆盖 |
| ACC-RBAC-03 | RBAC 矩阵脚本 | `bash scripts/rbac_matrix.sh` 在独立端口 `11012` 与临时工作目录跑通；覆盖各角色关键允许 / 拒绝 | 自动（Linux 脚本） | 报告 `ACC-RBAC-03`；`scripts/rbac_matrix.sh` | 不适用 | 未本地执行（CI `e2e-verify.yml` 工作流定义） |

## 6. 实例、文件、世界与备份

| ID | 检查项 | 预期行为 | 方法 | 证据 / 结果位置 | Windows 本机 | Linux |
|:---|:---|:---|:---|:---|:---|:---|
| ACC-INST-01 | 实例 CRUD | `POST /instances` 创建；`GET /instances`、`GET /instances/{id}` 可见；`PUT` 更新；`DELETE` 停止进程并删除记录，但**保留**实例数据目录、备份与计划任务；管理端删除确认文案与后端语义一致（不声称删除数据）；`view` 不能创建（403） | 自动（API）/ 手工 | 报告 `ACC-INST-01` | 见报告（最终结果） | CI 单测覆盖 |
| ACC-INST-02 | 启动 / 停止 / 重启 | `start` 进入 Starting 后到达 Running；`stop` 优雅停止并回到 Stopped；`restart` 按预期收敛；控制台 `stop` 命令生效；失败路径回到可解释状态 | 自动 / 手工 | 报告 `ACC-INST-02` | 跳过或部分：本环境无真实 MC 服务端 / JRE，见报告 | 未本地验证（CI 单测覆盖状态机） |
| ACC-INST-03 | 失败回滚与状态真实性 | spawn 失败回滚到 Crashed / desired=false，且回滚前发出的迟到 `Starting` 事件不得覆盖回滚结果；`Starting` 180s 回收；`Stopping` 残留回收；端口账本唯一性；不把运行中实例在重启后误报 Stopped | 自动（单测 + 可行 API） | 报告 `ACC-INST-03`；`instance/registry.rs` 测试 | 见报告 | CI ubuntu 单测覆盖 |
| ACC-INST-04 | 控制台 / 日志 / 事件通道 | `/instances/{id}/logs/ws` 先回填最近日志再推增量；`/events/ws` 推送状态 / 指标 / 下载进度；断线重连与 REST 回填由前端 `useLiveSocket` 处理，服务端不保留游标 | 自动（WS）/ 手工（UI） | 报告 `ACC-INST-04`；`admin/src/useLiveSocket.ts` | 见报告 | 未本地验证 |
| ACC-INST-05 | 预检 / EULA / 克隆 / spec / 版本比对 | 预检返回端口 / 磁盘 / EULA 结果（Windows 磁盘项已知失效）；`eula=false` 阻止启动；接受 EULA 后续可启动；`spec` PUT 不越权；克隆跨节点只落本地；版本比对可返回 | 自动 / 手工 | 报告 `ACC-INST-05` | 未纳入本机运行（需真实实例 / 核心；见报告） | CI 单测覆盖部分 |
| ACC-DATA-01 | 世界导出与备份隔离 | 世界导出写入 `data/exports/<instance_id>/<world>-<stamp>-<rand>.zip`（返回 `BackupInfo{id=filename, path=data/exports/...}`），**不**出现在备份列表、不向 `data/backups` 写入；世界下载同样走随机后缀的 `data/exports/`，24h 清理；导入 / 下载路径与备份隔离 | 自动（API + 数据目录检查） | 报告 `ACC-DATA-01`；`instance/worlds.rs`、`instance/registry.rs`、`cocktail-init/src/files.rs` | 见报告（最终结果） | CI 单测覆盖 |
| ACC-DATA-02 | 备份 CRUD / 预览 | 备份落 `data/backups/<instance_id>/<timestamp-millis>-<8hex>.zip`；列表 / 创建 / 预览 / 删除接口可用；同秒内连续备份生成不同 ID / 文件，不互相覆盖；含 `..` 等路径穿越的备份 ID 在备份 / 恢复 / 删除 / 预览均返回 400 `非法备份名`；世界导出目录不计入备份；删除备份不误删导出 | 自动（API） | 报告 `ACC-DATA-02` | 见报告（最终结果） | CI 单测覆盖 |
| ACC-DATA-03 | 恢复安全不变量 | 运行中 / 启动中 / 停止中拒绝恢复；运行时观测到存活进程也拒绝；恢复前自动快照（失败则取消恢复；工作目录缺失时跳过并告警；**快照不覆盖被恢复的那个备份**）；先完整解压到 staging，再旧目录改名 → 原子换入 → 失败回滚；损坏备份失败时原 workdir 原样保留；恢复不先清空实例目录 | 自动（API + 目录检查 / 单测） | 报告 `ACC-DATA-03`；`instance/registry.rs::restore_backup`、`cocktail-init/src/files.rs` | 见报告（最终结果） | CI 单测覆盖 |
| ACC-DATA-04 | 世界导入 / 重置安全 | 世界导入先完整解压到临时目录再原子替换，损坏 zip 失败时原世界保留、无临时目录残留；管理端重置世界必须经 `confirmDanger` 且输入世界名才执行；后端 `reset` 直接删除世界目录，**无服务端确认参数**、删除前不自动备份 | 自动（导入单测）/ 手工 / 静态 | 报告 `ACC-DATA-04`；`instance/worlds.rs` 测试 | 未纳入本机运行（破坏性 / 导入路径，仅手工复核；导入单测在 CI） | CI 单测覆盖导入；重置不适用 |
| ACC-DATA-05 | 文件管理 | 文件列表 / 读取 / 写 / 删除 / mkdir / 上传 / 下载可用；路径穿越被拒绝；上传体上限 2 GiB 且全量内存缓冲（已知 OOM 风险） | 自动（API / 单测） | 报告 `ACC-DATA-05` | 见报告 | CI 单测覆盖 |

## 7. 计划任务与自动化

| ID | 检查项 | 预期行为 | 方法 | 证据 / 结果位置 | Windows 本机 | Linux |
|:---|:---|:---|:---|:---|:---|:---|
| ACC-SCHED-01 | 计划任务 CRUD 与失败语义 | `backup` / `restart` / `command` 计划任务可创建 / 列出 / 删除；`schedules` 及 `next_run` / `enabled` **只持久化在 `data/state.json`**（无 SQLite 表；`state.json` 缺失或损坏会丢计划；AT-D 已改为 tmp + rename 原子写入）；失败按 60s 重试，连续 5 次自动停用并写 `schedule.disabled` 审计与面板事件；失败计数 / 健康状态仅进程内存，重启清零 | 自动（单测 / API） | 报告 `ACC-SCHED-01`；`instance/registry.rs` 相关测试/审计记录；`data/state.json` | 见报告（单测 / 脚本） | CI ubuntu 单测覆盖 |
| ACC-SCHED-02 | 自动化规则 | `/automations` 规则 CRUD 受 `automations` 权限约束；规则执行不绕过 Job / 审计语义 | 自动 / 手工 | 报告 `ACC-SCHED-02` | 未纳入本机运行（见报告） | CI 单测覆盖 |

## 8. 通用 Unit 与 Job

| ID | 检查项 | 预期行为 | 方法 | 证据 / 结果位置 | Windows 本机 | Linux |
|:---|:---|:---|:---|:---|:---|:---|
| ACC-UNIT-01 | process Unit（Windows）生命周期 | 创建 `process` Driver Unit（长时命令，如 Python `http.server` 监听端口）→ `activate` 后 `desired=active`、观测为 `active` 且 TCP 就绪后 `healthy`；`GET /system/units/{id}/logs?tail=` 返回日志；`deactivate` 后 `inactive`；`DELETE` 可删除；运行时日志路径使用 Windows 安全的 `unit-<uuid>`（DB 与匹配仍用原 ID）；写审计 | 自动（API / 脚本） | 报告 `ACC-UNIT-01`；`scripts/acceptance_atd.py` | 见报告（最终结果） | CI ubuntu 单测覆盖 |
| ACC-UNIT-02 | Units / Jobs 管理端 | 列表 / 详情（spec、actions、instances、最近日志）/ 激活 / 停用 / Job 取消可用；loading / 空 / 错三态；导航入口可见；**无**创建 / 编辑表单（只读控制台） | 手工（UI）+ API | 报告 `ACC-UNIT-02` | 见报告 | 前端 lint / build 在 CI 覆盖 |
| ACC-UNIT-03 | 就绪、重启与观测 | 启动前端口预检；TCP 5s 就绪探针；重启退避 2/4/8…上限 60s，单周期最多 5 次；崩溃循环不因一次“启动成功”清零 attempts，只有连续稳定存活 60s 才重置预算（显式 activate 重新获得预算）；观测失败置 `unknown`/`failed`（不保留假 `healthy`）；attempts 仅进程内，控制面重启清零 | 自动（单测 + 可行 API） | 报告 `ACC-UNIT-03` | 见报告 | CI ubuntu 单测覆盖 |
| ACC-UNIT-04 | Unit 投影边界 | `units` 是 `instances` 的只读投影；实例投影不可经 Unit API 修改（`unit is managed by an adapter`）；`/system/unit-templates`、`/system/unit-drivers` 可读；无独立 Unit 权限词，沿用 `settings` | 自动（API / 单测） | 报告 `ACC-UNIT-04` | 见报告 | CI ubuntu 单测覆盖 |
| ACC-UNIT-05 | 停止 / 删除失败语义 | 进程 Unit 默认优雅停止；容器 stop 失败向上传播，`DELETE` 默认 409/502，`?force=true` 才删除并审计；`stop_mode` / `grace_secs` 对容器只是控制面预算（运行时仍 stop+remove）；容器日志采集未实现 | 自动（单测 / 负路径） | 报告 `ACC-UNIT-05` | 见报告（单元测试；无真实容器） | CI ubuntu 单测覆盖（容器不可用负路径） |
| ACC-JOB-01 | Job 状态机 | 13 态；默认 deadline 1800s（`COCKTAIL_JOB_TIMEOUT_SECS`）；watchdog 将超时 Job 置 `timed_out`；运行中取消为 best-effort；重启后 `unknown` / `cancelled` 收敛；`GET /system/jobs`、`/system/jobs/{id}` 支持 `unit` / `state` / `limit`；`POST /system/jobs/{id}/cancel` 受 `settings` 权限 | 自动（单测 + API） | 报告 `ACC-JOB-01`；`jobs.rs` 测试 | 见报告（最终结果） | CI ubuntu 单测覆盖 |

## 9. 重启、持久化与平台形态

| ID | 检查项 | 预期行为 | 方法 | 证据 / 结果位置 | Windows 本机 | Linux |
|:---|:---|:---|:---|:---|:---|:---|
| ACC-CONT-01 | 控制面重启持久化 | 同一数据目录重启控制面：管理员账号 / 实例 / Unit 记录仍在；重新登录或会话仍有效（按实现）；`/health` 正常；Job 恢复收敛；临时数据目录与端口在验收脚本结束后清理 | 自动（脚本） | 报告 `ACC-CONT-01` | 见报告（最终结果） | CI 单测覆盖部分 |
| ACC-CONT-02 | 热接管运行中实例 / Unit | 控制面重启时仍在运行的实例 / Unit 被认回，不误报 Stopped；Windows 通过命名管道继续写控制台；Unix detached 由 `cocktail-runtime` 监督 | 自动 / 手工 | 报告 `ACC-CONT-02` | 见报告（如脚本可构造运行中 Unit / 实例则验证） | 未本地验证 |
| ACC-CONT-03 | embedded / detached 差异 | Windows 使用 embedded（control 退出带走 `cocktail-init` 子进程），detached 被禁用；Unix 默认 detached + systemd 双服务，`cocktail-control stop-runtime` 停止自动重拉；`COCKTAIL_RUNTIME_EMBEDDED=1` / `COCKTAIL_RUNTIME_DISABLED=1` 语义符合文档 | 静态 / 手工 | 报告 `ACC-CONT-03`；`docs/operations.md`、`docs/architecture.md` | 静态确认（Windows embedded） | 未本地验证（CI 工作流定义） |
| ACC-CONT-04 | 数据存储与迁移 | SQLite `data/cocktail.db` 为实例 / Unit / Job / 审计等主存储（20 张表）；**`data/state.json` 仍是计划任务（`schedules` / `next_run` / `enabled`）的唯一存储**，必须随数据迁移 / 备份，缺失或损坏会丢计划；`state.json` 写入原子化（tmp + rename）；`master.key` 必须随数据迁移；跨版本 schema 无显式 migration 框架（未验证） | 静态 + 手工 | 报告 `ACC-CONT-04` | 见报告（如有数据迁移验证） | 未本地验证 |

## 10. 更新检查、社区、内容 / 插件、JRE 与网络运维

| ID | 检查项 | 预期行为 | 方法 | 证据 / 结果位置 | Windows 本机 | Linux |
|:---|:---|:---|:---|:---|:---|:---|
| ACC-UPD-01 | 更新检查 | `GET /update/status`、`/update/assets` 返回 200 与版本 / 资产信息；AT-D 版本解析正确；仅检测，无自动升级；更新检查的 egress 例外在安全文档中披露 | 自动（API） | 报告 `ACC-UPD-01` | 见报告（最终结果）（无外网时记录降级行为） | CI 单测覆盖解析 |
| ACC-COMM-01 | 社区接口 | 封禁 / 工单 / 排行榜 / 玩家档案 / 玩家操作记录接口受 `players` 相关权限约束；玩家名白名单校验；玩家自助门户未实现 | 自动（API / 单测） | 报告 `ACC-COMM-01` | 未纳入本机运行（见报告） | CI 单测覆盖 |
| ACC-COMM-02 | 教程进度 | 教程列表 / 我的进度接口可用；进度为内存态、重启丢失；列表进度恒 0（已知缺陷） | 静态 / 手工 | 报告 `ACC-COMM-02` | 未纳入本机运行（已知缺陷） | 不适用 |
| ACC-PLUG-01 | 内容仓库与插件管理 | Modrinth / Hangar / Spiget 搜索与安装、插件 / Mod 启停与上传可用；依赖外网；下载走 egress 校验（更新检查 / JRE 为披露的例外） | 手工 / 自动（需网络） | 报告 `ACC-PLUG-01` | 未验证（本环境未做外网安装验证） | 未本地验证 |
| ACC-PLUG-02 | WASM 插件与扩展中心 | 4 个 WASM 插件（watchdog / speclint / gameops / esplus）以 `wasm32-unknown-unknown` 构建通过；默认进程内 Extism；扩展中心列表 / 重载可用；可选 `.NET` 宿主由 `COCKTAIL_PLUGIN_HOST` 指定；插件包无签名；插件表单可渲染类型有限 | 自动（构建）+ 手工 | 报告 `ACC-PLUG-02` | 见报告（构建 / 单测） | CI ubuntu 构建覆盖（本轮未本地执行） |
| ACC-JRE-01 | JRE 管理 | `/java` 列表、安装 / ensure / 删除可用；缓存命中时 `java -version` 校验，meta 不符会重建；依赖外网与真实 JRE | 自动（需网络）/ 手工 | 报告 `ACC-JRE-01` | 未验证：本环境无真实 JRE 下载验证（见报告） | 未本地验证 |
| ACC-NET-01 | netops 与机群 | netops 规则 CRUD、全局网络信息、`kick` / `resync`、`fleet/bulk` 可用（`fleet/bulk` 的 `delete` 额外要求 `settings`，仅 `admin` / `superadmin`）；Windows 需要管理员；IPv6 即时踢连接缺失，只能下防火墙规则；Linux 依赖 ufw / firewalld | 手工（需管理员） | 报告 `ACC-NET-01` | 未纳入本机运行（需管理员；见报告） | 未本地验证 |
| ACC-NET-02 | 防火墙与权限前提 | Windows 普通权限下仅实例 / 文件类功能可用；全局网络与防火墙需管理员；Linux 安装 / 防火墙需 root / sudo；文档与实际一致 | 静态 / 手工 | 报告 `ACC-NET-02`；`docs/operations.md` | 静态确认 | 未本地验证 |

## 11. 安装、升级与迁移

| ID | 检查项 | 预期行为 | 方法 | 证据 / 结果位置 | Windows 本机 | Linux |
|:---|:---|:---|:---|:---|:---|:---|
| ACC-INSTALL-01 | Windows 便携 zip | `scripts/package-windows.ps1` 产出 `dist/cocktail-<version>-windows-x64.zip`；包含 `cocktail-control.exe`、`cocktail-init.exe`、可选 `cocktail-runtime.exe` / `cocktail-agent.exe`、`web/`、`cocktail.env.example`、`Start-Cocktail.cmd`、`README.txt`；解压启动后 `/api/v1/health`、`/`、manifest、`sw.js`、tutorials、更新检查探活通过（CI `windows-smoke.yml`） | 自动（CI 工作流）/ 手工 | 报告 `ACC-INSTALL-01`；`.github/workflows/windows-smoke.yml` | 见报告 / CI 工作流；未在本机单独验包则如实标注 | 不适用 |
| ACC-INSTALL-02 | Linux 包与 systemd | deb / rpm / tar.gz 产物命名符合规范；payload 含 `/usr/bin/cocktail-control`、`/usr/bin/cocktail-init`、`/usr/bin/cocktail-runtime` 与 `/usr/share/cocktail/web/index.html`；安装后 systemd 双 unit、健康 / 安全头 / setup、密钥 0600、purge 通过（CI `install-smoke.yml`） | 自动（CI 工作流） | 报告 `ACC-INSTALL-02`；`.github/workflows/install-smoke.yml` | 不适用 | 未本地执行（CI 工作流定义） |
| ACC-INSTALL-03 | 升级与回滚 | 停止 control（detached 可保留 runtime）→ 备份 `data/`（含 `master.key`）→ 安装新包 / 替换 zip 二进制与 `web/` → 启动 → 检查 `/api/v1/health`、管理端、热接管；回滚 = 旧包 + 恢复 `data/`；同时升级两个 systemd 服务；跨版本 SQLite 反向兼容未验证 | 手工（按 `operations.md` §10） | 报告 `ACC-INSTALL-03`；`docs/operations.md` §10 | 未纳入本机运行（见报告） | 未本地验证 |
| ACC-INSTALL-04 | 数据迁移 | 整目录迁移 `data/`（含 `master.key` 与 `state.json`）；`state.json` 仍承载计划任务（无 SQLite 表），缺失 / 损坏会丢计划；`master.key` 丢失后已加密字段不可恢复；Windows zip 迁移整目录复制；无显式 schema migration 框架（未验证） | 手工 + 静态 | 报告 `ACC-INSTALL-04`；`docs/operations.md` §4 | 见报告（如有迁移验证） | 未本地验证 |
| ACC-INSTALL-05 | MSI（可选） | `scripts/package-windows-msi.ps1` + WiX v3 为可选产物；缺 WiX 时 zip 仍生成且 CI 不失败；MSI 安装路径 / 服务注册 / 文件名未验证，不是门禁 | 静态 / 手工 | 报告 `ACC-INSTALL-05`；`packaging/windows/Cocktail.wxs` | 未验证（本环境不验 MSI） | 不适用 |

## 12. 明确未验证 / 延期项（不作为 AT-D 通过条件）

| ID | 检查项 | 预期 / 范围 | 方法 | 证据 / 结果位置 | Windows 本机 | Linux |
|:---|:---|:---|:---|:---|:---|:---|
| ACC-DOCKER-01 | 容器实例 / `container` Unit | 代码已包含 attach stdin 缓存、`stop+remove`、workdir 需绝对路径、podman 兼容、`stop_mode` 预算等修复；**未在真实 Docker / Podman 上验证**；容器日志采集未实现；容器名 32 bit 前缀碰撞未见修复 | 手工（需 Docker/Podman） | 报告 `ACC-DOCKER-01`（说明未验证）；`feature-freeze.md` §3 | 未验证：环境无 Docker / Podman | 未验证：环境无 Docker / Podman |
| ACC-DOCKER-02 | Docker 状态接口（引擎不可用） | Docker 不可用时 `GET /docker/status` 返回不可用而非崩溃；`DOCKER_HOST` 可覆盖 | 自动 / 手工 | 报告 `ACC-DOCKER-02` | 未验证（见报告） | 未验证 |
| ACC-LINUX-01 | Linux 本地验收缺口 | 本环境只有 Windows；Linux 未本地运行；CI `ubuntu-latest` 运行 fmt / clippy / 四包测试、WASM 构建、admin lint+build；aarch64 仅打包脚本支持、未实测 | — | 报告 `ACC-LINUX-01`；`.github/workflows/checks.yml` | 不适用 | 未本地验证；CI 覆盖（本轮未本地执行） |
| ACC-LINUX-02 | Linux detached / systemd / e2e / 安装冒烟 | `cocktail-runtime` detached、systemd 双服务、`rbac_matrix.sh`、`e2e_verify.sh`、`install-smoke.yml` 仅在 Linux 可执行；本环境未运行；工作流定义存在不等于本轮已执行 | 自动（Linux CI） | 报告 `ACC-LINUX-02`；`docs/development.md` | 不适用 | 未本地验证（CI / 脚本定义） |

## 13. 文档与发布材料

| ID | 检查项 | 预期行为 | 方法 | 证据 / 结果位置 | Windows 本机 | Linux |
|:---|:---|:---|:---|:---|:---|:---|
| ACC-DOCS-01 | 文档链接与版本一致 | `README.md`、`docs/README.md`、`docs/development.md`、`docs/operations.md`、`admin/README.md`、发布说明均写 AT-D / `26Q4.08.AT-D.01` / 工作树 semver `26.4.8-AT-D-01`；无 `26.4.11-DP` / “Developer Preview” 残留；相对链接可解析；命令与仓库一致；新增文档在索引中 | 自动（链接 / 文本检查）+ 手工 | 报告 `ACC-DOCS-01`；文档 owner 自查记录 | 见报告（QA / Lead 复核） | 不适用 |
| ACC-DOCS-02 | 验收报告 | `docs/acceptance-report.md` 存在，含日期 2026-12-17、基线 / 环境、逐 case 结果（verified / failed / skipped + 证据）、缺陷（严重度 / 责任方）、明确结论；本文件链接它而不复制结果 | 静态 | 报告 `ACC-DOCS-02` | 见报告 | 不适用 |
| ACC-DOCS-03 | 发布说明有效性 | `docs/releases/26Q4.08.AT-D.01.md` 存在；首行为 `# Cocktail Manager 26Q4.08.AT-D.01`；含 `## Changes`、`## Known issues`、`## Upgrade notes`（另有 `## Approval`）；发布脚本对非 DT 阶段的文件存在性与必需小节校验通过；整篇作为 Release 正文 | 自动（脚本校验）+ 静态 | 报告 `ACC-DOCS-03`；`scripts/release` 测试 | 见报告（release-version 脚本校验） | CI 可执行脚本校验 |
| ACC-DOCS-04 | 不夸大与不虚报发布 | 文档与报告明确：Docker / Podman 未真实验证、Linux 未本地验证、JRE / 真实 MC 未验证；`v26Q4.08.AT-D.01` 尚未发布（无 tag / Release），发布需维护者在 Actions 手动执行；不把单元测试说成端到端验收 | 静态 | 报告 `ACC-DOCS-04`；`README.md`、`feature-freeze.md`、发布说明 | 自查 + 复核 | 不适用 |

## 14. AT-D → AT 的退出标准

晋级 **AT** 必须同时满足以下条件，并由维护者给出书面批准。任一条件未满足则不晋级；可以发布 `26Q4.08.AT-D.02` 继续修复，或由维护者书面接受为 AT 阶段的已知项（仅限 P2 与明确列出的验证缺口）。

| 编号 | 退出条件 | 证据 |
|:---|:---|:---|
| EXIT-01 | 冻结范围（§2、§3 及 `feature-freeze.md` §2）内的每个验收项在 [acceptance-report.md](./acceptance-report.md) 中有明确结果（verified / failed / skipped + 原因），没有未分类项；本计划中标注“未纳入本机运行”的项必须在报告中逐项说明去向（接受 / 延期 / 补验） | 验收报告结论 + 本矩阵 |
| EXIT-02 | 冻结范围内 P0 缺陷 **0 个未修复**；P1 缺陷 **0 个未修复**，或每个未修复 P1 都由维护者书面接受并写入 `Known issues`；P2 全部登记为已知问题 / 已接受限制并排期 | 验收报告“缺陷”章节 |
| EXIT-03 | 身份与版本一致：`/health` 返回 `26Q4.08.AT-D.01` / release `26Q4`，管理端 About 与发布说明一致；`ACC-ENV-03`、`ACC-ID-01..04` 通过 | 报告 `ACC-ENV-03`、`ACC-ID-*` |
| EXIT-04 | 自动化门禁通过：发布提交上的 CI `checks` 全绿（fmt、clippy、四包测试、WASM 插件构建、admin lint + build）；release 脚本单测通过；验收脚本在 Windows 上通过或所有失败均已解释 | CI 运行结果 + 报告 `ACC-ENV-02` |
| EXIT-05 | Windows 本机验收覆盖冻结范围的关键路径：身份 / setup / 登录 / CSRF / 登出 / RBAC 负向、实例 CRUD、备份与世界导出的隔离不变量、恢复安全不变量（或明确接受的未覆盖原因）、process Unit 生命周期、Job 列表 / 状态、控制面重启持久化；报告结论为 `pass`，或 `conditional` 且附带维护者接受的未决项清单 | 验收报告结论 + `ACC-*` |
| EXIT-06 | Linux 差异有明确结论：CI `ubuntu-latest` 检查在发布提交上通过（或维护者书面接受缺口）；未做 Linux 本地验收这一事实在报告、README 与发布说明中保留；aarch64 仍标注未实测 | CI 结果 + 报告 `ACC-LINUX-*` |
| EXIT-07 | 安装 / 升级 / 迁移：Windows zip 或本机运行路径已验证；升级步骤（停 control → 备份 `data/` 含 `master.key` 与 `state.json` → 安装 / 替换 → 启动 → 检查 health / 管理端 / 热接管）与回滚步骤有记录；从 DP / DT 数据目录升级或迁移的结果已验证，或作为已接受风险由维护者书面接受并列入 AT 检查项（含跨版本 SQLite schema 迁移未验证、计划任务只存 `state.json` 的披露） | 报告 `ACC-INSTALL-*`、`ACC-CONT-04`；`operations.md` §10 |
| EXIT-08 | 明确未验证项（Docker / Podman、真实 JRE 下载与 `java -version` 校验、真实 MC 启动 / 停止、Linux 本地运行、netops 管理员路径、MSI）已逐项列入 `Known issues` / 已接受限制，**不得**写成已验证；Docker / Podman 与 MSI 不作为 AT-D 阻塞项 | 报告 + 发布说明 `Known issues` |
| EXIT-09 | 文档与发布材料完整：README、docs 索引、development、operations、admin README、feature-freeze、acceptance 一致；`docs/acceptance-report.md` 就绪；`docs/releases/<AT 版本>.md` 在晋级发布前写好并通过脚本校验；发布说明含变更、已知问题、升级注意、批准行 | `ACC-DOCS-*`；发布脚本校验 |
| EXIT-10 | 冻结纪律：AT-D 期间无非例外的新功能 / 破坏性变更 / 未记录的范围变更；所有例外在 `feature-freeze.md` 例外日志中登记并已复验；延期项未被静默删除 | `feature-freeze.md` §7、§8 |
| EXIT-11 | 维护者书面批准进入 AT（PR / Release 草稿或明确书面指令），并在 Actions 手动发布目标版本；tag / Release 由维护者创建，CI 不自动晋级 | 维护者批准记录 + Actions 运行 |

> AT-D 入口本身（2026-12-17）已由维护者批准；上面是 **AT-D → AT** 的晋级门槛。AT-D 验收结论为 `conditional` 时，未决项须在 AT 阶段有 owner、缓解措施与关闭时间，且不得包含未修复的 P0。

## 15. 已接受限制与风险（AT-D 口径）

下列内容在 AT-D 期间**不阻塞**晋级，但必须保留在 README / 验收报告 / 发布说明的 `Known issues` 中；若验收发现实际影响比下表更严重，按缺陷升级处理。

| 编号 | 限制 / 风险 | 影响 | 后续节点 |
|:---|:---|:---|:---|
| LIM-01 | Docker / Podman 容器路径未实测（含 attach stdin、优雅 stop、workdir 绝对路径、podman 兼容、日志采集） | 容器实例 / Unit 不承诺可用；不得作为 AT-D 通过依据 | BT-D 真实容器回归 |
| LIM-02 | Linux 无本机验收；aarch64 仅打包脚本支持 | Linux 行为由 CI 单测 / 工作流覆盖，未做本地端到端；aarch64 未实测 | AT / BT-D 实机 |
| LIM-03 | 真实 JRE 下载 / 校验与真实 MC 启动 / 停止未在本环境验证 | 装核、JRE 管理、启动 / 停止的端到端未闭环验证 | AT / BT-D |
| LIM-04 | 多节点半成品（seq/ack 无持久化、无心跳超时、agent 重启不 adopt、节点离线 120s 回收） | 多节点运维不可靠 | AT / BT-D |
| LIM-05 | 无 HA，SQLite 单文件 | 不适用于高可用场景 | 路线图 |
| LIM-06 | `units` 表是 `instances` 只读投影；P3b 未做 | 通用 Unit 不是独立主数据；实例不可经 Unit API 修改 | 后续版本线 |
| LIM-07 | Unit 只读控制台，无创建 / 编辑表单；Driver 表单 / 依赖图 / 时间线（P7）未做 | 通用 Unit 管理依赖 API | 后续版本线 |
| LIM-08 | Unit 仅 TCP 5s 就绪探针；重启 attempts 仅进程内存；无 HTTP / 进程级健康检查 | 健康判断有限，重启计数会清零 | 后续版本线 |
| LIM-09 | 计划任务存储：`schedules` 及 `next_run` / `enabled` 只存 `data/state.json`（无 SQLite 表）；失败计数 / 健康状态仅进程内存 | `state.json` 缺失或损坏会丢计划任务；重启后失败计数清零；AT-D 已把 `state.json` 写入改为 tmp + rename 原子替换，但不等于 SQLite 级持久化；备份必须包含 `state.json` | 后续版本线（补 SQLite 表） |
| LIM-10 | 文件上传 / 下载全量内存缓冲（body 上限 2 GiB）；世界下载读入内存后删除 | 大文件 OOM 风险 | 后续版本线 |
| LIM-11 | 世界重置 API 无服务端确认、不自动备份；UI 已要求输入名称 | 直接 API 调用可误删世界 | 已知风险，文档提示 |
| LIM-12 | 视频教程进度内存态、列表进度恒 0 | 教程进度不可靠 | 后续版本线 |
| LIM-13 | `server.properties` 全量重写丢注释；运行中改端口漂移 | 配置注释丢失 / 端口不一致 | 后续版本线 |
| LIM-14 | 默认监听 `0.0.0.0:11011` 明文；`?token=` 可能进日志；Cookie `Secure` 需手动开启；Windows 密钥无 ACL；插件无签名；自实现加密未第三方审计；登录锁定内存态；审计覆盖未穷举 | 安全边界，部署必须加固 | 安全排期 / RC-D |
| LIM-15 | 跨版本 SQLite schema 无显式 migration 框架；反向兼容未验证 | 升级 / 回滚需先备份 `data/`（含 `master.key`） | AT / BT-D |
| LIM-16 | MSI 为可选产物、未验证；WiX v7 独立脚本未被 CI 调用 | 不以 MSI 作为安装门禁 | RC-D |
| LIM-17 | `experimental/` 模块不可用（自定义 RBAC、SSO、workflow、S3 / WebDAV、Prometheus、OpenAPI、i18n 等） | 不作产品承诺 | 后续版本线 |
| LIM-18 | 容器 Unit `stop_mode` / `grace_secs` 只是控制面预算；容器日志未采集；容器名 32 bit 前缀碰撞风险 | 容器 Unit 运维能力有限 | BT-D |
| LIM-19 | 社区玩家自助门户未实现；更新检查仅检测、无自动升级；`cocktail update --channel=` 不存在 | 不是完整自助 / 升级闭环 | 后续版本线 |
| LIM-20 | 实例崩溃自动重启固定 2s、无退避 / 尝试上限（A-15，未复核）；Unit 的指数退避不适用于实例 | 开启 `auto_restart` 时崩溃循环会持续快速重启 | AT / BT-D |
| LIM-21 | Windows 启动前磁盘预检走 `df`，在 Windows 上静默失效（A-16，未复核） | Windows 预检结果缺少磁盘项 | AT / BT-D |

> 限制清单与 [README](../README.md)“已知限制”及 [operations.md](./operations.md) 保持同步；README 若与验收报告冲突，以验收报告的实际结果为准并回头改 README。

## 16. Windows / Linux 差异

| 维度 | Windows | Linux | 本轮验证口径 |
|:---|:---|:---|:---|
| 运行时形态 | embedded：control 以子进程 + stdin/stdout JSON-RPC 拉起 `cocktail-init`；**detached 禁用** | 默认 detached：`cocktail-runtime --serve` + Unix socket，受 systemd 双服务监督；`COCKTAIL_RUNTIME_EMBEDDED=1` 可强制 embedded | Windows 本机验收；Linux 未本地验证（CI 单测 / 工作流定义） |
| 控制面退出 / 重启 | 退出会带走 `cocktail-init` 子进程；重启后命名管道继续写已运行进程 | control 重启不停止 detached runtime；实例持续运行 | Windows 持久化 / 热接管按报告；Linux 未本地 |
| 安装 / 服务 | 便携 zip（`Start-Cocktail.cmd`）；MSI 可选（需 WiX） | deb / rpm + systemd 双服务 + `/etc/cocktail/cocktail.env`；安装 / 防火墙需 root / sudo | Windows 本机路径；Linux CI 安装冒烟工作流定义，未本地执行 |
| 权限前提 | 防火墙 / 全局网络 / 踢连接需管理员；普通权限仅实例 / 文件类 | 安装、防火墙、端口需 root / sudo；Docker 管理需 `docker` 组 | 管理员路径未纳入本机运行 |
| 密钥 / 文件权限 | 仅 Unix 设 0600；Windows 未做 ACL 加固（未验证） | 密钥文件 0600（安装冒烟断言）；数据目录属主需匹配运行用户 | 静态 / CI 安装冒烟 |
| netops | IPv4 `SetTcpEntry` 即时踢连接；IPv6 仅防火墙规则 | ufw / firewalld 管理登记端口 | Linux 未本地验证 |
| 测试覆盖 | CI `windows-latest` 跑四包 `cargo test`；`windows-smoke.yml` 对 zip 做启动 / health / 静态资源探活；本机 AT-D 验收脚本 | CI `ubuntu-latest` 跑 fmt / clippy / 四包测试 / WASM / admin；`install-smoke.yml`、`e2e-verify.yml`、`rbac_matrix.sh` | 本环境仅执行 Windows 本机验收；Linux 结果仅在 CI 实际运行后成立 |
| 本轮结论 | 以 [acceptance-report.md](./acceptance-report.md) 为准 | 不声称本地验证；缺口见 `ACC-LINUX-01/02` 与 LIM-02 | — |

## 17. 安装 / 升级 / 迁移检查清单

**全新安装 / 首次运行**

1. Windows：解压 zip（或本机运行构建产物）→ 启动 `cocktail-control` → 首次访问进入 setup，创建 superadmin 并重新登录。预期：`ACC-ID-01`、`ACC-AUTH-01` 通过。
2. Linux：CI `install-smoke.yml` 覆盖 deb 安装、systemd 双 unit、健康 / 安全头 / setup、密钥 0600、purge；本环境不执行，见 `ACC-INSTALL-02`。

**升级（AT-D 及其后）**

1. 停止 `cocktail-control`（detached 模式下 `cocktail-runtime` 可继续运行实例）。
2. 备份 `data/`，**必须包含 `master.key`**（丢失后已加密字段不可恢复）**与 `state.json`**（计划任务只存于此，缺失或损坏会丢计划任务）。
3. Windows：替换 zip 内二进制与 `web/` 静态目录（或解压新包并迁移 `data/`）；Linux：安装新 deb / rpm。不要只替换二进制而保留旧 `web/`，否则可能出现新旧前端 / 后端不匹配。
4. 启动服务，检查 `/api/v1/health`（版本、`status=ok`）、管理端可打开、实例热接管是否正常、`/events/ws` 是否正常。
5. detached 建议同时重启 `cocktail-control` 与 `cocktail-runtime`，避免版本不一致（未验证）。

**回滚**

1. 装回旧版本包 / 旧二进制与 `web/`；恢复升级前备份的 `data/`。
2. 注意：跨版本 SQLite 反向兼容**未验证**（LIM-15）；回滚前先离线备份当前 `data/`。

**迁移**

1. 整目录迁移 `data/`（含 `master.key`、`state.json`、`cocktail.db`、`instances/`、`backups/`、`exports/`）；`data/state.json` 不只是兼容快照——计划任务（`schedules` / `next_run` / `enabled`）只存于此，缺失或损坏会丢计划任务。
2. 迁移后检查 `data/` 属主与 `master.key` 权限（Unix 0600；Windows 依赖 NTFS ACL 加固，未验证）。
3. 从旧版（DP / DT）数据目录升级：需验证启动后 SQLite schema 兼容与数据可见；如本环境未执行，必须在验收报告中记为未验证 / 已接受风险，并列入 AT 检查项。

## 18. 冻结例外流程

与 [feature-freeze.md](./feature-freeze.md) §7 相同：范围外变更必须由维护者书面批准，记录在例外日志，实现带测试与文档，QA 复跑受影响验收项，并同步 `Known issues` / `Upgrade notes`。P0 安全 / 数据丢失问题可先修复后补记录，但必须在同一变更内完成确认与文档更新。**验收计划本身不授权任何范围变更。**

## 19. 相关文档

- 功能冻结与 AT-D 声明：[feature-freeze.md](./feature-freeze.md)
- 验收结果（QA 所有）：[acceptance-report.md](./acceptance-report.md)
- 本版本发布说明：[releases/26Q4.08.AT-D.01.md](./releases/26Q4.08.AT-D.01.md)
- 版本号、发布流程与脚本：[development.md](./development.md)、`scripts/release/README.md`
- 部署、升级与排障：[operations.md](./operations.md)
- 安全边界：[security.md](./security.md)
- 项目总览与已知限制：[../README.md](../README.md)
- 组织规范：[versioning.md](https://github.com/CocktailMC/docs/blob/main/versioning.md)（AT-D 定义）、[release.md](https://github.com/CocktailMC/docs/blob/main/process/release.md)（阶段批准与发版清单）、[testing.md](https://github.com/CocktailMC/docs/blob/main/process/testing.md)（测试命令）
