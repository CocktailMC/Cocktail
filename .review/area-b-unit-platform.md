# B 区评审：Unit / Job / Driver / runtime / agent 新平台（P1–P3a）

| 项 | 值 |
|:---|:---|
| 审查对象 | `crates/cocktail-control/src/{units,unit_driver,jobs,runtime_host,init_client,cluster,agent_runtime,hardening,openapi}.rs`、`crates/cocktail-unit/*`、`crates/cocktail-init/src/*`、`crates/cocktail-shared/*`、`api/handlers/{system,nodes}.rs` |
| 对照基准 | `.trae/documents/cocktail-orchestration-roadmap.md`（P3a 落地记录/未做项）、`.trae/documents/cocktail-system-rfc.md`（P1/P2/P2.5 状态章节）、`README.md` |
| 方法 | 只读静态审查 + 关键点短命令验证（未跑 cargo build/test；容器引擎本机不可用） |
| 结论口径 | P0＝主平台核心路径直接不可用/可直接造成数据损坏；P1＝高风险或“看起来完成但有洞”；P2＝一般成熟度问题 |

---

## 1. 结论摘要

1. **P3a 的“通用 Unit 能跑”只在 Linux 上成立**：通用 Unit ID 形如 `unit:<uuid>`，process Driver 把它当 instance_id 传给 runtime 生成 `data/logs/<id>.console.log`，Windows 上含 `:` 的路径非法（已实测报“不支持给定路径的格式”），所以 **process Unit 在 Windows 上 100% 启动失败**，而 README 没有把 P3a 标成 Unix-only。
2. **“已落地”的生命周期缺三块硬语义**：停止/删除一律 `StopMode::Force`（SIGKILL，无 graceful 选项，有状态服务会丢数据）；容器 stop 失败被吞掉仍写 `inactive/dead` 且 DELETE 返回 204（容器继续占端口）；无健康检查却把 `healthy=true` 直接写库，端口冲突也不预检，Job 在根本没有就绪的情况下记为 succeeded。
3. **Job 只是同步写前日志，不是调度器**：无 deadline（`deadline_at` 从不写、`TimedOut` 从不产生）、运行中 Job 不可取消（cancel 只接受 queued/blocked/ready）、HTTP 请求最长可阻塞 30 分钟（`process.launch/container.unit_spawn` 超时 1800s）；control 重启后通用 Unit 的 Job 一律变 `Unknown` 且 `resolve_unknown` 只认 `instances`，永远无法收敛。
4. **P3a 没有任何可观测性出口**：process Unit 的 runtime 事件被 `discard_events()` 丢弃，容器 Unit 不 follow logs，没有 `/system/units/{id}/logs|metrics|events` 路由；出问题只能看数据库里的 `unit_state` 字符串，且 runtime 断连/容器引擎不可用时该字符串会无限期停留在 `active/healthy`。
5. **多节点与文档的“完成度”高于实现**：agent 命令 fire-and-forget（ack 无条件回发、seq 从不补发）、心跳没有超时判定（节点可“假在线”）、远端 Starting 无超时；agent 自身重启无法 reattach 正在跑的实例；`openapi.rs` 是死代码（`/api/v1/openapi.json` 未注册），且 Unit/Job 端点完全没写进文档。

> 与宣称的差距：README 对“健康检查/自动重启/Force kill”三条边界披露是诚实的，但“非 Minecraft 服务可以直接作为 Unit 管理”在 Windows 与默认容器路径上不成立；roadmap §3.1 的 `UnitSpec`（health/replicas/env）与实现不一致；RFC P2 的“reconcile 以 units 期望状态为源”实际是反向投影（units 每次 persist 被 instances 覆盖）。

---

## 2. 发现清单（按严重度排序）

| 编号 | 功能 | 证据（file:line） | 不成熟表现 | 影响 | 严重度 | 建议 |
|:---|:---|:---|:---|:---|:---|:---|
| B-01 | process Driver 启动 | `unit_driver.rs:298`（instance_id=`id`="unit:<uuid>" 传入 launch）→ `cocktail-init/src/process.rs:384,766-770`（`open_console_log` 拼 `data/logs/<id>.console.log`） | Unit ID 含 `:`；Windows 文件名非法。已在本机用 .NET `File.Open` 实测 `data/logs/unit:abc.console.log` 返回“不支持给定路径的格式”，`build_command` 因此返回 Err | **Windows 上 P3a 核心 process Driver 完全不可用**；错误表现为 400 + 路径报错，reconcile 反复失败；README 未声明 Unix-only | **P0** | 日志文件路径对 id 做与 `workdir_for` 同款安全编码（或改用 uuid 短哈希）；补 Windows 单测/CI；README 明确平台矩阵 |
| B-02 | Unit stop/delete 优雅性 | `unit_driver.rs:447-452`（硬编码 `StopMode::Force`）；`cocktail-init/src/process.rs:655-658,856-878`（Force→SIGKILL/taskkill /F）；对比实例路径 `instance/registry.rs:705`（Graceful） | 通用 Unit 停止、删除、reconcile 对齐全部强制终止，无 stop_mode/grace_period 配置，也不复用 runtime 已实现的 Graceful（30s 等待） | 任何有状态服务（数据库、消息队列、自建服务）被 Unit 管理时，每次停止/删除都可能丢数据/坏文件；与“通用编排平台”定位冲突 | P1 | `driver_spec`/UnitSpec 增加 `stop_mode`+`grace_secs`；默认 graceful，超时才 force；DELETE 复用同一语义 |
| B-03 | container Driver deactivate | `unit_driver.rs:478-488`（`container.unit_stop` 失败仅 warn，随后 `observe(..., "inactive","dead")`）；`system.rs:307-313`（DELETE 先 deactivate 再删行） | 引擎不可用/stop 失败时仍把期望与观测都写成 inactive/dead，API 返回成功 | 容器仍在运行并占端口，面板显示已停止/已删除；重新创建同端口 Unit 失败，用户无法定位；与 README“停止/删除会 stop + remove”不符 | P1 | stop 失败时保留 `failed/last_error` 并返回 502/409；DELETE 提供 `?force=true` 才允许删记录，`force` 分支写审计 |
| B-04 | 健康检查/就绪/端口预检 | `unit_driver.rs:318-327,387-397`（launch 成功即 `healthy=Some(true)`、`active/running`）；`business.rs` 无端口检查（对比实例 `instance/registry.rs:278 ensure_port_free`）；`jobs.rs:334-341`（op 返回即 Job succeeded） | 没有 readiness/health 概念，`healthy` 是“启动调用返回了”而不是“服务可用”；端口冲突、进程立刻退出都检测不到；Job succeeded 语义空洞 | 用户看到 active/healthy/succeeded 但服务实际不可用（如命令写错、端口被占）；排障成本高，自动化无法据此告警 | P1 | 加最小 readiness（TCP connect 或 HTTP/命令探针，超时 5–10s），未通过则 `activating`→`failed`；Job 只在 ready 后 succeeded；加 Unit 端口冲突预检 |
| B-05 | 自动重启/期望状态收敛 | `unit_driver.rs:507-601`（reconcile 只标记一次 failed，不重启）；`cocktail-unit/src/unit_spec.rs:104-127,142`（restart 默认 on-failure/3）；`system.rs:232`（创建时写入默认 restart）；README 已声明“自动重启尚未接入” | UnitSpec 里存在 restart/resources/deps，默认值还是 on-failure，但执行层完全忽略；reconcile 对 `desired=active`+进程已死只写一次 failed，之后既不重启也不收敛，留下 desired active / state failed 的永久矛盾 | 用户按 spec 语义认为会重启；崩溃后服务永久停着而无告警；desired-state 不可信 | P1 | 要么按 restart policy 指数退避重启并记录 attempts，要么从 spec/API 移除这些字段并在响应标注 `ignored`；reconcile 对矛盾状态做收敛（重启或置 inactive） |
| B-06 | Job 超时/取消/同步执行 | `jobs.rs:291-350`（HTTP 等待 op 完成）；`jobs.rs:515-538`（cancel 仅 queued/blocked/ready）；`init_client.rs:212-239`（launch 类 RPC 超时 1800s）；`db.rs:276`（deadline_at 从不写）；`JobState::TimedOut` 全仓未产生 | 没有 deadline、没有运行中取消、没有 202+轮询；一次容器拉取/启动失败可以阻塞 HTTP 请求 30 分钟，客户端超时后服务端仍在跑，用户重试会撞幂等键返回 running | 面板请求超时/挂死；无法取消卡住的操作；重试语义混乱（“job currently running, use a new key”） | P1 | 引入 deadline 与 `TimedOut`（由 run 外层 watchdog 写）；P4 前也至少做“202+job_id+轮询”；cancel 支持 Cancelling 并向 runtime 下发停止 |
| B-07 | 崩溃恢复（Job Unknown） | `jobs.rs:544-600`（重启把 running→Unknown）；`jobs.rs:614-618`（`instance_from_unit` 后只查 `instances`，通用 Unit 直接 return）；`jobs.rs:521-529`（Unknown 不允许 cancel） | 通用 Unit 的 activate/deactivate Job 在 control 重启后永远停在 Unknown（非终态），既不收敛也不可取消 | 面板出现永久“进行中”的 Job；审计/排障被污染；用户误以为操作仍在执行 | P1 | `resolve_unknown` 增加通用 Unit 分支：按 `unit_state`+pid/容器状态+desired 收敛为 Succeeded/Failed；或对通用 Unit 直接按观测收敛后允许 cancel |
| B-08 | Unit 可观测性（日志/指标/事件） | `unit_driver.rs:157-159,301-306,282-306`（`discard_events()`，事件无消费者）；`cocktail-init/src/process.rs:113-184`（日志仅写 console 文件+丢弃的 broadcast）；`cocktail-init/src/runtime.rs:225-229`（容器 attach_stdout=false）；`api/mod.rs:10-52`（无 unit logs/metrics 路由）；`unit_driver.rs:162-179`（只写 DB 不 `state.publish`） | 通用 Unit 没有日志 API、没有指标、状态变化不进 events/ws；容器 Unit 完全没有日志采集；runtime 断连或容器引擎不可用时（`unit_driver.rs:604-609` 直接 return）`unit_state` 永久停留最后一次 `active/healthy` | “能管理”退化为“能启停”；故障无法定位；状态展示会长期撒谎（stale observed_at 无人使用） | P1 | Unit 日志 ring buffer + `/system/units/{id}/logs(/ws)`；容器 `docker logs follow`；observations 走 `state.publish`；观测失败写 `unknown` 并把 `observed_at` 过期为不健康 |
| B-09 | container 命名/复用 | `cocktail-shared/src/runtime.rs:8-20`（取 id 前 12 个字母数字 → "unit"+8 位 hex，32bit 空间）；`cocktail-init/src/container.rs:162-164`（同名容器 running 就直接当作本 Unit 成功） | 名字空间小且 spawn 不校验容器归属；deactivate 失败留下的旧容器/旧 spec 容器会在下次 activate 被直接复用，新 spec 静默不生效 | 极端情况两个 Unit 撞名：B 的 activate 显示 A 的容器，B 的 stop 会杀掉 A 的容器；常见情况：改 spec 后仍跑旧配置 | P2 | 名称用完整 uuid 或短 hash，并给容器打 `cocktail.unit=<full id>` label；复用前校验 label 与 spec hash |
| B-10 | container workdir / bind mount | `unit_driver.rs:140-155`（默认 workdir=`data/units/<id>` 相对路径）、`:352-379`（原样下发）；`cocktail-init/src/runtime.rs:178-184`（`Mount.source = spec.workdir`） | 默认工作目录是相对路径，却被直接当作 bind mount 的宿主机路径；Docker Engine 要求 source 为绝对路径 | **默认配置下容器 Unit 大概率 spawn 失败**（README 两个容器示例都没有 workdir）；错误信息来自 docker，用户难以理解 | P1（待确认：本机无容器引擎，未实测；按 Docker API 语义推断） | control 侧对 workdir `canonicalize` 后再下发；校验路径位于允许根目录内（见 B-13） |
| B-11 | 多节点投递/心跳 | `cluster.rs:236-248`（send_down 仅入 unbounded 队列，无 ack 等待）；`:97-107`（out_seq 每连接从 1 重来）；`:225-232`（ack 只落库/内存，无重放）；`:153-174,266`（心跳只更新指标；online=WS map 是否含 key，无超时）；`agent_runtime.rs:133-140`（apply 后无条件 Ack，失败也 Ack）；`instance/registry.rs:320-340`（远端 start 立即返回）；`cocktail-shared/src/proto.rs:106`（PROTOCOL_VERSION 无协商） | 命令可能在断线瞬间丢失且无人知道；ack 不代表执行；节点断电/网络半开时长期“在线”；远端实例可永久卡在 Starting；协议版本不匹配只记录不拒绝 | 远端启动“点成功了但没启动”，且无重试/无超时告警；多节点运维不可信 | P1 | 短期：心跳超时判离线、Starting 超时、send 前检查并回滚状态、拒绝协议版本不匹配；中期：按 RFC P5 做 outbox+seq 重放，agent 只在执行成功后 Ack |
| B-12 | Unit 操作审计 | `api/handlers/system.rs:203-314`（create/update/delete/activate/action 均无 `util::audit`）；对比实例操作 `instance/registry.rs:334,491,674,733,781` 均审计 | 通用 Unit 的创建、删除、启停、任意命令 action 全部无审计；只有 Job 表带 actor（且 Job 可被 COCKTAIL_JOBS=0 关掉） | 谁在什么时候创建/删除了服务、对哪个 Unit 执行了什么命令无法追责；合规与事故复盘缺口 | P2 | 所有 Unit 变更/action 写审计（actor+unit_id+action+params 摘要），与实例操作对齐 |
| B-13 | Unit 权限与敏感信息 | `lib.rs:669-686`（`/system/units` 写操作→"settings"，读→"view"）；`rbac.rs:235-280`（admin 角色含 settings）；`units.rs:411-429`（spec 原样返回）；`unit_driver.rs:54-55,361`（container env 明文入库）；`unit_driver.rs:140-155`（workdir 无白名单限制） | 持有 settings 的管理员可通过 process/container Driver 在宿主机任意 workdir 执行任意命令（等价 host RCE，无白名单、无二次确认）；observer 只读即可读到容器 env 中的密码；workdir 可指向任意目录（容器可 bind mount 整盘） | 权限模型与 D9/`supervisor::PermissionBoundary` 不在同一层次；“只读角色”可能读到机密；误用/越权缺少护栏 | P2 | 新增 `units.*` 权限域；敏感字段（env 匹配 KEY/SECRET/TOKEN/PASSWORD）脱敏返回；workdir 限制在 data 根；危险 action 二次确认 |
| B-14 | OpenAPI 文档 | `openapi.rs:1-13,605-612`（声明 `/api/v1/openapi.json` 与 `/ready`、`/metrics`）；`lib.rs:22`（仅 `mod openapi`）；`api/mod.rs:10-52`（无 openapi/ready/metrics 路由，也无任何 `openapi::spec()` 调用） | 整份 OpenAPI 是死代码：没有任何路由对外提供，且完全没收录 P3a 的 `/system/units*`、`/system/jobs*`；还声明了不存在的 `/ready`、`/metrics` 与 `/storage`、`/i18n` 等 | 对外文档不可用且与实现脱节，用户/AI 集成只能靠猜；评审无法作为契约依据 | P2 | 注册 `GET /api/v1/openapi.json`（公开）并把 spec 生成接到真实路由表（或删除文件避免误导）；补 Unit/Job 端点与权限 |
| B-15 | 期望状态语义（create/PUT） | `system.rs:203-243`（接受 `desired`，但 body 无 deps/restart/resources 字段，全部 Default）；`units.rs:597-634`（create 时 `unit_state` 固定写 inactive）；`system.rs:245-292`（PUT 改 desired 只改行不触发 driver）；`unit_driver.rs:566-598`（reconcile 对“desired active 但未运行”不启动） | 创建 `desired:"active"` 或 PUT `desired:"active"` 只落库，不会启动；body 里写的 spec 之外字段（health/replicas/env）不可达；create 的 spec JSON 里还带默认 `restart:on-failure` 但被忽略 | API 语义自相矛盾：`desired=active`+`state=inactive` 永久并存，调用方无法仅靠 API 达成声明状态 | P2 | 二选一：create/PUT 触发 reconcile 启动；或强制 desired=inactive 并在文档说明；响应暴露 `ignored_fields`；把 deps/restart/resources 纳入请求体或删除 |
| B-16 | container 重启策略 | `cocktail-init/src/runtime.rs:186-189`（RestartPolicy=unless-stopped） | 容器由 Docker 自行无限重启（无退避上限），control 完全不知情；与 README“自动重启尚未接入”矛盾，Unit 仍显示 active/healthy | 应用崩溃循环被 docker 掩盖，用户看到“健康”的服务其实在反复重启；与 Unit 期望状态（inactive/failed）脱节 | P2 | 设 `no`，重启交给 control 的 restart policy（与 B-05 一起设计）；至少改为 `on-failure` + `maximum_retry_count` 并在 reconcile 中 reconcile 容器状态为 failed |
| B-17 | 双主数据/投影 | `units.rs:162-286`（从 Instance 推导 4 个 Unit）、`:297-405`（每次 persist 全量 upsert+覆盖 state/desired）、`state.rs:257-280`（persist 调 sync_snapshot）；`instance/registry.rs:848-852`（reconcile 以 units 为期望源） | RFC P2 声称“reconcile 以 units 的 desired 为期望状态源”，实际 units.desired 由 instances 反推，并在每次 persist 时被覆盖；直接写 units 表（或未来 P3b 迁移脚本）会被下一次 persist 冲掉 | “Unit 成为主数据”是假象：任何基于 units 的外部写/对账都会漂移；P3b 反转时会暴露 | P2 | 明确单一写主：P3a 期间在文档/代码注释声明 units 为只读投影（并禁止写 API 修改 adapter unit——目前 `update_unit` 已拒绝，但 DB 层无保护）；增加“persist 后 units==instances”对账测试；P3b 再切写主 |
| B-18 | agent 自身重启恢复 | `agent_runtime.rs:41-42`（lives 每次启动为空 HashMap）、`:160-180`（Welcome 后按 desired 重放 Apply）、`:196-266`（无 handle 就 `spawn_live`）；agent 侧无 pid 持久化/adopt RPC | agent 进程重启后无法接管仍在运行的实例：会重新 spawn，通常因端口占用失败并报 Crashed，而旧进程继续跑成孤儿 | 节点上“面板显示崩溃/实际在跑”的经典双实例/幽灵进程问题；多节点运维不可信 | P2 | agent 持久化 {instance_id,pid,start_time,workdir} 并在启动时先 adopt；或 Welcome 前先扫描端口并上报 Unknown 让控制面决策 |

---

## 3. 建议优先修复顺序

1. **先让 P3a 在 Windows 上可用（B-01）**：日志路径编码 + Windows CI 单测。这是“已落地”能否成立的前提，成本最低、收益最大。
2. **把停止/删除做成安全语义（B-02、B-03）**：graceful 默认 + 可配超时；stop 失败必须反映到 API 与状态，DELETE 不再吞错。避免用户数据/端口被“隐形占用”。
3. **把状态说真话（B-04、B-08）**：最小 readiness + 端口预检；观测失败置 unknown；补 Unit 日志接口。让“active/healthy/succeeded”与事实一致。
4. **明确重启语义（B-05、B-16）**：要么实现 restart policy 并加退避/attempts，要么从 spec/API 移除 `restart` 等字段；容器去掉 unless-stopped。
5. **Job 生命周期闭环（B-06、B-07）**：deadline→TimedOut、运行中可取消、重启后通用 Unit 的 Unknown 能收敛；至少加 HTTP 层超时避免请求悬挂。
6. **修正默认路径与命名（B-10、B-09）**：workdir 绝对化+根目录约束，容器名用完整 id + label 校验。
7. **权限与审计收口（B-12、B-13）**：Unit 危险操作审计；敏感 env 脱敏；新增 units 权限域，避免“settings 即 host RCE”。
8. **多节点可信度（B-11、B-18）**：心跳超时/Starting 超时/协议版本拒绝；agent 重启 adopt；outbox 留待 RFC P5 但要在 UI 明示当前限制。
9. **文档/契约收口（B-14、B-15、B-17）**：OpenAPI 接入或删除；desired 语义二选一并写进 README；声明 units 是 instances 的只读投影。

---

## 4. 其他低优先级观察（未进表）

- **Job 无保留策略**：`jobs/job_events` 从不删除（`db.rs:261-307`，全仓无 `DELETE FROM jobs`），长期运行/定时备份场景下 SQLite 无界增长；审计表反而有 `prune_audit`。
- **schema 领先实现**：`job_deps`、`resource_locks`、`jobs.deadline_at`、`jobs.seq` 建表但无任何代码写入（`db.rs:276,291-314`），容易被误读为“DAG/锁已实现”。
- **process Driver 不支持 env**：`LaunchKind::Process` 无 env 字段（`cocktail-shared/src/runtime.rs:69-74`），与 roadmap P3a 的 `command/args/cwd/env` 不符；code-server 之类需要环境变量的服务只能靠 shell 包装。
- **`hardening::ConcurrencyGate`/`QuotaTracker` 是死代码**（`hardening.rs:328-421`，全仓仅测试引用），RFC §5.4 的“全局/节点/类型并发上限”没有落地；目前并发只靠 runtime 的 token/reservation 去重。
- **`/system/units` 列表不刷新观测**（`system.rs:111-119`）而详情会刷新（`:121-131`），列表可能长期显示旧状态；`list` 还逐 Unit 查询 state/instances（N+1）。
- **`container.unit_spawn` 的 pid 可能为 0**（`cocktail-init/src/container.rs:181-187` + `runtime.rs:258`），随后 `observe` 会写入 `pid=Some(0)`，前端无法区分“无 pid”和“pid=0”。
- **Unit 删除不清理 `data/units/<id>` 工作目录**（`unit_driver.rs:140-155,261`），反复创建/删除会留下孤儿目录与磁盘占用。
- **`runtime_host` 拉起 manager 失败后的等待窗口**（`runtime_host.rs:121-126,220-236`：spawn 成功后仅等 8s）可能回退 embedded，同时把刚拉起的 manager 留成孤儿进程；版本不匹配只 warn 不拒绝/不升级（`:179-185`），升级后旧 manager 继续服务会带来 ABI 风险。

---

*本报告只读分析，除本文件外未修改仓库任何内容。*
