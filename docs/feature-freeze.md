# 功能冻结与 AT-D 阶段声明

> 2026-12-19 维护者批准按现有范围推进 26Q4.08.AT.01，前提是候选提交通过 CI 与验收。以下原始 AT-D 声明及其版本仅用于回溯。例外见 §7，后续限制见 [AT 发布说明](releases/26Q4.08.AT.01.md)。

> 状态：**生效中**（自 2026-12-17）
> 阶段：**AT-D**（Developer Acceptance Testing / 开发者验收测试）
> 目标版本：`26Q4.08.AT-D.01`（工作树 semver `26.4.8-AT-D-01`；构建号 `+B<run_number>` 在发布时由 CI 生成）
> 上一公开版本：`v26Q4.07.DT.01`
> 批准：维护者 2026-12-17 指令——开始 feature freeze 并进入 AT-D
> 发布状态：**尚未发布**。本文只记录批准、范围与变更规则；tag 与 GitHub Release 需由维护者在 GitHub Actions 手动创建（步骤见 [development.md](./development.md)）。

## 1. 决定

1. 自 **2026-12-17** 起进入功能冻结（Feature Freeze），并由最新的公开 DT 线晋级到 **AT-D** 阶段。冻结的是**功能范围**，不是缺陷修复：AT-D 期间继续修复缺陷、安全与数据完整性问题。
2. 上一公开版本为 `v26Q4.07.DT.01`（DT 线；本季度此前的 DP 版本为 `v26Q4.03.DP.02`，最近公开的 DP 并非本次入口）。目标版本为 **`26Q4.08.AT-D.01`**：主版本取 08，因为 07 已被 `v26Q4.07.DT.01` 使用，基于该 tag 之后的提交。该版本当前**尚未发布**；是否发布、何时发布由维护者在 GitHub Actions 执行 `DT release` 工作流决定。CI 不会因日期或 PR 数量自动把 DT 晋级到 AT-D。
3. 验收对象、检查项与证据位置见 [acceptance.md](./acceptance.md)；在 Windows 上实际执行的验收结果、缺陷与结论见 [acceptance-report.md](./acceptance-report.md)（由 QA 维护，本文件不复述结果）。发布说明源文件为 [releases/26Q4.08.AT-D.01.md](./releases/26Q4.08.AT-D.01.md)。
4. 本冻结比组织规范 [versioning.md](https://github.com/CocktailMC/docs/blob/main/versioning.md) 的最低要求更早：规范在 AT 阶段才要求“Feature Scope 基本确定”，在 BT 阶段才“Feature Freeze 正式生效”。本项目把范围冻结提前到 AT-D 入口，使 AT-D 与 AT 都在同一冻结范围内修缺陷。

## 2. 冻结范围（AT-D 验收对象）

下表是 AT-D 验收与缺陷修复的范围。范围内的能力仍可能存在已知缺陷（见 §4），缺陷是否阻塞晋级由 [acceptance.md](./acceptance.md) 的退出标准与验收报告判定；不要因为进入 AT-D 就默认“全部无缺陷”。

| 域 | 冻结范围 | 边界说明 |
|:---|:---|:---|
| 实例生命周期 | 实例 CRUD、启动 / 停止 / 重启、优雅 `stop`、装核、EULA、预检、克隆、spec、版本比对、启动失败回滚、`Starting`/`Stopping` 残留回收、端口账本 | 真实 Minecraft 服务端启动依赖 JRE 与网络；本环境未下载真实核心，见 [acceptance.md](./acceptance.md) |
| 控制面热接管 | 控制面重启后认回运行中的进程 / 容器；Windows 命名管道、Unix detached runtime | “运行中实例跨重启”的实际验证受本环境限制，见验收报告 |
| 控制台 / 指标 / 事件 | 实例日志 WebSocket（先回填再增量）、命令发送、`/events/ws` 状态与指标事件、断线重连与 REST 回填 | TPS 依赖核心输出，Vanilla 常取不到；指标不是资源精确计费依据 |
| 文件与世界 / 备份 | 文件浏览 / 读写 / 上传 / 下载 / mkdir；世界列表 / 导出 / 导入 / 下载 / 重置；备份创建 / 列表 / 预览 / 删除 / 恢复 | 世界导出与下载落 `data/exports/<instance>/`（随机后缀、24h 清理），与备份隔离；恢复前自动快照已在代码中实现，实际结果以验收报告为准；备份 / 恢复 / 删除 / 预览拒绝路径穿越 ID |
| 计划任务与自动化 | 定时备份 / 重启 / 指令；失败重试、连续失败自动停用与审计；自动化规则 CRUD | `schedules` 及 `next_run` / `enabled` 存入数据库 control_state，旧 SQLite 首次从 state.json 迁移；连续失败次数一并保存，重启后延续（§4） |
| 玩家管理 | kick / ban / pardon / op / deop / 白名单；玩家名与 RCON 命令动词白名单校验 | 其余玩家动作走 `/players/{name}/rcon` 或 `/rcon/exec` |
| 通用 Unit 与 process Driver | Unit CRUD / 激活 / 停用 / 日志 / 模板 / Driver schema；`process` Driver 的 command / args / port / `stop_mode`；TCP 5s 就绪探针；启动前端口预检；指数退避重启；观测失败置 `unknown`/`failed` | `units` 表仍是 `instances` 的只读投影；UI 为只读 Units/Job 控制台，无创建 / 编辑表单 |
| Job | 13 态状态机、deadline（默认 1800s，`COCKTAIL_JOB_TIMEOUT_SECS`）、超时 `timed_out`、运行中取消（best-effort）、重启后恢复收敛、列表 / 详情 / 取消接口 | 取消不保证运行时侧动作回滚；不承诺分布式事务 |
| 内容与插件 | Modrinth / Hangar / Spiget 搜索与安装；插件 / Mod 启停与上传；WASM 插件（watchdog / speclint / gameops / esplus）；可选 `.NET` 宿主；扩展中心列表 / 重载 | 内容仓库依赖外网；插件包无签名；插件表单可渲染类型有限 |
| 认证 / RBAC / 2FA | 首次 setup、登录 / 登出、HttpOnly + SameSite=Strict 会话 Cookie、CSRF、TOTP 2FA（关闭需密码 + 验证码）、五档 RBAC + 受限 `plugin` 角色、机器 Token、限流、审计 | 未实现 SSO / OIDC / LDAP 与自定义 RBAC（在 `experimental/`） |
| 网络运维 netops | 规则 CRUD、全局网络信息、即时踢连接 / 重同步、机群批量操作 | Windows 需管理员；IPv6 即时踢连接缺失，只能下防火墙规则 |
| JRE 管理 | JRE 列表 / 安装 / ensure / 删除；缓存命中时 `java -version` 校验 | 依赖外网下载；本环境未做真实 JRE 下载验证 |
| 社区 | 封禁 / 工单 / 排行榜 / 玩家档案 / 玩家操作记录 | 玩家自助门户未实现 |
| 更新检查 | `/update/status`、`/update/assets`、资产列表与版本解析 | 仅检测，无自动升级 |
| 安装 / 升级 / 迁移 | Windows 便携 zip 与可选 MSI；Linux deb / rpm / tar.gz + systemd 双服务；首次启动 setup；升级与回滚步骤；`state.json`（含计划任务）与 SQLite 数据迁移 | Windows 本机验证；Linux 仅 CI / 打包脚本，未本地验证 |
| 文档与验收 | README、`docs/`、`admin/README.md`、`scripts/release/README.md`（release-version 所有）；验收计划、验收报告与发布说明 | 文档中的“可用 / 有缺陷 / 未验证”口径必须与验收结果一致 |

## 3. 明确不在 AT-D 范围 / 延期

以下内容**不是** AT-D 的验收对象，也不因“在代码里存在”而视为已交付。它们进入后续阶段（AT / BT-D / BT）或下一版本线，并在 [acceptance.md](./acceptance.md) 的“已接受限制”中显式列出。

| 延期项 | 现状 / 原因 | 计划节点 |
|:---|:---|:---|
| P3b 原生 Unit 主数据、创建 / 编辑表单 | `units` 表仍是 `instances` 的只读投影；Unit 页面为只读控制台 | 后续版本线（P3b） |
| 多节点 / Agent 加固 | 命令 seq/ack 未持久化、无心跳超时、agent 重启不 adopt 运行中实例；节点离线 120s 回收 `Starting`/`Stopping` 是当前行为 | AT / BT-D 稳定性阶段 |
| Docker / Podman 全量验证 | 本环境无 Docker / Podman；容器实例与 `container` Unit 的 attach stdin、stop+remove、podman 兼容、workdir 绝对路径、日志采集均**未实测**。本轮代码修复不构成容器路径已验证 | BT-D（届时需真实容器回归） |
| `experimental/` 模块接线 | 自定义 RBAC、SSO / OIDC / LDAP、workflow 引擎、内容寻址备份、S3 / WebDAV、Prometheus / 告警 / 诊断、Webhook 重试、OpenAPI 生成、i18n 均不参与编译 | 后续版本线 |
| SSO / RBAC 扩展、S3 / WebDAV 备份 | 未接线；备份只支持本地 zip | 后续版本线 |
| 高可用（HA）、多副本、事务 DAG、Allocator | 数据库端点切换已批准，控制面多副本与自动选主仍延期 | 路线图 |
| 自动升级 | 更新检查仅检测，无下载 / 安装 / 回滚闭环 | 后续版本线 |
| 社区玩家自助门户 | 未实现 | 后续版本线 |
| Unit Driver 表单、依赖图、Job 时间线（P7） | 未实现；仅有只读 Units/Job 页面 | 后续版本线 |
| Linux 本地运行验证 | 本环境仅有 Windows；Linux 只有 CI `ubuntu-latest` 单测与工作流定义，无本地实机验收 | AT / BT-D（CI 已覆盖的部分见验收报告） |
| MSI 完整安装验证 | MSI 为可选产物，需要 WiX；CI 不作为门禁 | RC-D 发行管线阶段 |
| 视频教程进度持久化、默认监听收紧、`?token=` 短时票据、登录锁定落库、Windows 密钥 ACL、插件签名、自实现加密第三方审计 | 评审 P2 / 安全边界项，未纳入 AT-D 冻结范围修复 | AT / BT / RC-D 按风险排期 |

## 4. 范围内的已知缺陷与已接受限制

以下问题在 AT-D 开始时**仍然存在**，不因 feature freeze 而消失；它们要么在本轮修复并以验收报告为准，要么作为已接受限制进入 AT / 后续阶段。权威结果以 [acceptance-report.md](./acceptance-report.md) 为准。

| 项 | 当前状态 | AT-D 处理 |
|:---|:---|:---|
| 计划任务恢复 | control_state 保存调度配置、下次执行时间和连续失败次数。旧记录缺少计数时从 0 开始 | 备份数据库与旧 state.json，AT 复查第 5 次失败停用和成功后计数清零 |
| Unit 重启 attempts 仅进程内存；只有 TCP 就绪探针 | 重启退避 2/4/8…上限 60s、单周期最多 5 次；崩溃循环不因单次启动成功清零 attempts，连续稳定存活 60s 才重置预算（显式 activate 重新获得预算）；观测失败置 `unknown`/`failed`；无 HTTP / 进程级健康检查 | 以验收报告为准；不做新健康检查能力 |
| 世界重置 API 无服务端二次确认 | 后端直接删除世界目录；管理端已用 `confirmDanger` 要求输入名称确认 | 已知风险；验收只确认 UI 确认与删除语义，不新增服务端确认协议 |
| 备份恢复前快照与恢复数据完整性 | 代码在恢复前自动创建快照（工作目录不存在时跳过；快照不覆盖被恢复的备份；失败则取消恢复）；先完整解压再 staging → rename → 回滚；损坏备份失败时原 workdir 保留；备份 ID 改为时间戳 + 随机后缀并拒绝路径穿越 | 需验收确认；未见证据前不写成“已验证” |
| 附件与传输全量内存缓冲 | 上传 / 下载读入内存，body 上限 2 GiB，大文件有 OOM 风险 | 已接受限制；不改为流式 |
| 多节点半成品、无 HA | 见 §3；README 与运维手册已披露 | 已接受限制；不作为 AT-D 通过条件，也不得宣称高可用 |
| 容器路径未实测 | 见 §3；文档与验收报告必须保持“未实测” | 延期至 BT-D，明确不作 AT-D 通过条件 |
| 插件包无签名；插件 Token 为宿主级受限 `plugin` 角色 | 无每插件 scope；插件可读文件 / 环境 | 已知安全边界；不承诺沙箱隔离 |
| 视频教程进度内存态、列表进度恒 0 | 已知缺陷 | 已接受限制；不阻塞 AT-D |
| `server.properties` 全量重写丢注释、运行中改端口漂移 | 已知缺陷 | 已接受限制；文档披露 |
| 实例崩溃自动重启固定 2s、无退避 / 上限（A-15）；Windows 磁盘预检静默失效（A-16） | 未复核的已知缺陷；Unit 的指数退避不适用于实例 | 已接受限制；记录在验收限制与发布说明 `Known issues` |
| 默认监听 `0.0.0.0:11011` 明文、`?token=` 可进日志、Cookie `Secure` 需手动开启 | 安全边界，见 [security.md](./security.md) | 部署加固要求；不作为 AT-D 功能变更 |
| 跨版本 SQLite schema 迁移无显式 migration 框架 | `db.rs` 启动时建表；反向兼容未验证 | 升级前备份 `data/`；作为升级 / 迁移风险记录 |

## 5. AT-D 期间允许的变更

冻结期间允许、且**不需要**单独例外审批的变更：

- 缺陷修复：P0 / P1 / P2 缺陷，尤其是数据完整性、状态真实性、失败语义与平台兼容性问题。
- 安全修复：认证 / 授权 / CSRF / 2FA / Token / 注入 / 越权 / 密钥权限等问题。
- 数据完整性与恢复：备份 / 恢复 / 世界导出 / 端口账本 / 迁移相关的正确性修复。
- 兼容性修复：Windows / Linux 差异、打包、路径、systemd、PowerShell / bash 脚本。
- 验收与测试：补齐 `scripts/acceptance_atd.py`、单元 / 集成测试、CI 覆盖；测试修复不得通过删除断言掩盖缺陷。
- 文档修正：版本、阶段、命令、限制与验收结果同步；链接与口径修正。
- 与验收发现直接相关、且不改变外部 API 契约 / 数据 schema / 默认行为的小范围设计修正：需在变更说明中写明原因与影响，并让 QA 复跑受影响验收项。

## 6. 禁止的变更

未经 §7 例外批准，AT-D 期间禁止：

- 新功能、新页面、新端点、新数据表、新 Driver / 新插件类型；把实验性模块接入产品。
- 破坏性 API 变更、数据 schema 变更、需要不可逆迁移的存储调整。
- UI 大改 / 改名、导航结构重排、默认行为或默认值改变（例如默认监听地址、Cookie 策略、Token 语义）。
- 大规模架构重构、依赖大版本升级、引入新的外部服务依赖。
- 把 §3 的延期项提前实现并计入 AT-D 验收。
- 删除或收窄已冻结功能以“让验收通过”。
- 绕过验收报告直接改结论；在未实际验证时写入“已通过”或暗示已发布版本。

## 7. 冻结例外流程

1. **提出**：在 PR、任务或书面消息中说明：变更内容；关联的验收项 / 缺陷 ID；为什么必须在 AT-D 内做；影响面（API / schema / 数据 / 兼容 / 默认行为）；回滚方案；验证计划。
2. **批准**：由维护者给出书面批准（PR 评论、Release 草稿或明确的书面指令均可）。CI、QA 或开发者不能自行批准范围变更。
3. **记录**：批准后在本节“例外日志”追加一行；未批准的请求记录为“延期 / 已知问题”，不进入冻结范围。
4. **实施与复验**：实现必须带测试与文档；QA 复跑受影响的验收项；发布说明的 `Known issues` / `Upgrade notes` 同步更新。
5. **紧急情况**：P0 安全或数据丢失问题可先修复再补记录，但必须在同一变更内完成维护者确认、例外日志与文档更新。

### 例外日志

| 日期 | 请求 / 批准人 | 变更 | 关联 ID | 影响 | 验证 | 状态 |
|:---|:---|:---|:---|:---|:---|:---|
| 2026-12-17 | 维护者（启动指令） | 启动 feature freeze 并进入 AT-D；目标 `26Q4.08.AT-D.01` | 本次阶段转换 | 功能范围冻结 | 见 [acceptance-report.md](./acceptance-report.md) | 已批准（阶段转换本身） |
| 2026-12-19 | 维护者书面追认 | PostgreSQL、MySQL、主备连接切换与计划任务持久化 | 8b3d175 | 首次部署、认证、备份与迁移 | PostgreSQL 19 物理切换、MySQL 8.4 集成、SQLite 升级，详见验收报告 | 批准，MySQL 物理主备转 AT |
| 2026-12-19 | 维护者书面追认 | 跨平台自动与交互安装器 | 58443ae、83d2589 | 安装路径与首次启动 | 安装脚本单测 18 项，联网安装及真实部署转 AT | 批准 |

> 已登记的例外仅覆盖下表范围。未列出的功能仍适用冻结规则。

## 8. 与 AT / BT 冻结的关系

组织规范中的阶段要求：

- **AT**：主要功能已完成、Feature Scope 基本确定；不再随意加入大型功能；允许 Bug Fix、UI 修正、兼容性修复、性能优化与必要的小范围设计修改。
- **BT**：Feature Freeze 正式生效；只允许 Bug Fix、Security Fix、性能 / 兼容性修复、文档修复与小幅 UI/UX 调整；大型新功能延期。
- **AT-D**：规范允许一定程度的架构调整，本项目的冻结规则比规范更严格——只接受 §5 的修复类变更，以及经 §7 批准的例外。

本次冻结的效力：

1. 自 AT-D 入口（2026-12-17）生效，**贯穿 AT-D 与 AT**；AT-D → AT 是阶段晋级，不是解冻。
2. 进入 BT 后，组织规范的正式 Feature Freeze 接管，变更集合进一步收窄（只允许缺陷 / 安全 / 兼容 / 性能 / 文档 / 小幅 UI）。
3. 任何 AT-D 例外都必须在后续阶段继续记录；未完成的延期项在 BT-D / BT 的检查清单中延续，不得静默删除。

## 9. 发布与晋级

- **历史 AT-D 入口已批准**，但 `v26Q4.08.AT-D.01` 的 tag / GitHub Release **尚未创建**。发布只能由维护者在 GitHub Actions 手动执行 `DT release`（`confirm=release`、`stage=AT-D`、`bump=major`、`minor=01`）；流水线会校验发布说明文件存在且含必需小节（规则见 [development.md](./development.md) 与 `scripts/release/README.md`）。
- **AT-D → AT** 的退出条件、验收范围、已接受限制与 Windows / Linux 差异见 [acceptance.md](./acceptance.md)。晋级同样需要维护者书面批准，并在发布说明中列出变更、已知问题与升级注意。
- 发布说明源文件：[releases/26Q4.08.AT-D.01.md](./releases/26Q4.08.AT-D.01.md)。它是 GitHub Release 正文的来源，整篇使用；发布时由 CI 生成构建号与 tag，不在此文件里伪造构建号。

## 10. 相关文档

- 验收计划与退出标准：[acceptance.md](./acceptance.md)
- 验收执行结果：[acceptance-report.md](./acceptance-report.md)
- 本版本发布说明：[releases/26Q4.08.AT-D.01.md](./releases/26Q4.08.AT-D.01.md)
- 版本号与发布流程：[development.md](./development.md)
- 部署、升级与回滚：[operations.md](./operations.md)
- 项目总览与能力边界：[../README.md](../README.md)
- 组织规范：[versioning.md](https://github.com/CocktailMC/docs/blob/main/versioning.md)、[release.md](https://github.com/CocktailMC/docs/blob/main/process/release.md)、[testing.md](https://github.com/CocktailMC/docs/blob/main/process/testing.md)、[automation.md](https://github.com/CocktailMC/docs/blob/main/process/automation.md)
