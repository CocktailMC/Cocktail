# Cocktail System RFC：Unit / Job / Allocation

| 项 | 值 |
|:---|:---|
| 状态 | Draft v0.5（D1/D9 已决，P1/P2/P2.5 已落地） |
| 日期 | 2026-12-06 |
| 关联 | [cocktail-init-split.md](cocktail-init-split.md) |
| 适用版本 | 26.4.11-DP 之后 |
| 决策记录 | D1–D10，见 §3 |

---

## 0. 摘要

本 RFC 把 `cocktail-init` 的职责扩展为 `cocktail-system`：一套面向跨平台、多节点、多资源类型的 Unit 化运行时管理内核。核心是四层分离：

```text
Unit（管理什么） → Job（要做什么） → Scheduler（何时/按什么顺序做） → Allocation（在哪做）
                                        ↘ Supervisor（如何持续维持运行）
```

本文档冻结以下内容，作为后续实现的契约：

1. 术语与命名，解决 `target` 的三重歧义；
2. Unit / Group / Timer / Job 的对象边界与状态机；
3. Requires / Wants / After / Before / Conflicts 的精确语义（含跨节点）；
4. Job 持久化、幂等、Unknown 状态与崩溃恢复；
5. Allocation Manager 的资源模型、租约与多副本语义；
6. IPC 传输与协议消息；
7. crate 结构与 P0–P5（含 P2.5）迁移路线、验收标准。

**不追求**成为第二个 systemd：不做 PID 1、不做 cgroup 强制隔离、不做 system-wide 服务安装、不做实时迁移。只抽象"有跨节点生命周期语义"的资源。

---

## 1. 背景与问题

### 1.1 现状

| 能力 | 现有实现 | 问题 |
|:---|:---|:---|
| 进程监督 | `supervisor.rs` | `depends_on` 同时表达依赖与顺序；`start()` 串行；只托管 init 自身 |
| 编排 DAG | `workflow.rs` | 有校验/环检测/分层/Cron/审计链，但未接 router（openapi 声明了 `/workflows`） |
| 实例状态 | `instance/registry.rs` | 启动是线性事务；失败留下 `Starting`；无 Job 记录 |
| 节点执行 | `cocktail-init` | 持有 live handle；`Control owns configuration, authorization and placement` |
| 多节点 | `cluster.rs` / `agent_runtime.rs` | 有 seq/ack 字段，无持久化重发队列 |
| 放置 | `InstanceSpec.node_id` | 手工指定；`nodes` 表无 capacity/labels/taints |
| 备份 | `storage.rs` | Local/S3/WebDAV/Rclone 后端已有，调度是平面 interval |

### 1.2 要解决的五类问题

1. **操作不可追踪**：一次启动/备份是函数调用，重启后不知道进行到哪一步；
2. **失败不可恢复**：中途失败留下半状态，只能靠 reconcile 猜；
3. **依赖不可表达**：只有"依赖"，没有"仅排序"；没有互斥；
4. **放置不可策略化**：只能手工选节点，无法按容量/标签/反亲和分配；
5. **资源类型各自为政**：进程、容器、网络规则、备份、抓包各写一套生命周期。

---

## 2. 目标与非目标

### 2.1 目标

- 任何被管理资源都有统一的期望状态、观测状态、Job 历史；
- 依赖与顺序分离，无顺序约束的任务并行执行；
- 所有跨节点操作至少一次投递、幂等、可恢复；
- 放置与调度分离，支持多节点、多副本、反亲和；
- 单机路径不退化：本地分配器直通，不引入额外跳转；
- 对外 API 保持兼容，`instance` 收敛为 Unit 的 facade。

### 2.2 非目标（v1）

- 不做 PID 1 / init 系统；不接管系统引导；
- 不做 cgroup/Job Object 级强制隔离（沿用采样 + 超限动作）；
- 不安装 system-wide 服务；默认每用户运行；
- 不做实时迁移（live migration）；
- 不做通用约束求解器；
- 不发明新的 unit 文件 DSL（先程序化 spec + YAML 导入导出）；
- 不做多租户隔离（Enterprise 阶段再议）。

---

## 3. 决策记录

| ID | 决策 | 备选 | 状态 |
|:---|:---|:---|:---|
| D1 | 管理进程独立于 control 生命周期：每用户常驻 manager，control 作为客户端；默认按需拉起 detached 进程 | 继续做 control 子进程 / 混合 detach | **Accepted** |
| D2 | 聚合单元命名为 `Group`；放置目的地命名为 `Node` / `Endpoint`；`target` 不再作聚合名 | 继续用 `target` | Proposed |
| D3 | Unit 类型固定为 `service / container / capture / network / timer / group`；`backup`、`configuration` 是 Job，不是 Unit | 一切皆 Unit | Proposed |
| D4 | `Requires` 建立必要性，`After` 只排序；两者不互相隐含 | 依赖即顺序 | Proposed |
| D5 | Job 写前日志 + 幂等键 + Unknown 探测；Unit 状态与 Job 结果分表 | 只存最终状态 | **Accepted（P1 已实现）** |
| D6 | Allocator 输出 `Allocation(node, replica, epoch, lease)`，Placement 本身是 Job | 放置内联在调度里 | Proposed |
| D7 | 只有一个调度器：`workflow` 编译为 Job DAG，不再维护第二套执行器 | 双引擎并存 | Proposed |
| D8 | IPC 从匿名 stdin/stdout 迁移到具名端点（UDS / named pipe），带 token 与 peer 校验 | 保持 pipe | Accepted（随 P2.5 落地） |
| D9 | 特权操作引入 capability broker；manager 默认非特权，broker 只暴露类型化操作 | 直接以管理员运行 / 每次提权 | **Accepted** |
| D10 | v1 不引入 unit 文件 DSL，spec 由 API/YAML 导入 | systemd 风格 unit 文件 | Proposed |

> D1 与 D8 是破坏性最强的两项。结论是**要独立**：P1 先在现有 pipe 上完成 Job 内核，但协议层必须抽象 `Transport` trait；P2.5 切具名端点并默认 detached，embedded 模式保留给开发与 CI。
>
> D9 的结论是**不默认提权**：manager 保持用户态，特权收敛到可选的 `cocktail-priv` broker，按 capability 申请。

### 3.1 D1：manager 独立于 control 生命周期（Accepted）

**选择**：独立。control 退出、崩溃、升级都不再停止或暂停 runtime manager；manager 只在显式 `cocktail-control stop-runtime`（或 systemd 停止 runtime service）时退出。

**理由**：

1. Unit 语义要求"管理器"独立于"客户端"。否则 control 重启期间没有监督、没有崩溃重启、没有调度，Job 持久化只能恢复状态、恢复不了服务。
2. 多节点对称：本地节点与远端节点跑同一个 runtime manager，control 只是客户端。避免"本机特例"导致两套生命周期代码。
3. 升级窗口：控制面替换二进制不再暂停服务器监督；这是 Minecraft 面板最实际的需求。
4. 现有 `reattach_running` / `adopt_running` 已具备接管孤儿进程的能力，改造成本可控。

**实现约定**：

| 项 | 约定 |
|:---|:---|
| 启动 | control 连接 socket；不存在则按需拉起 **detached** manager（Unix `process_group(0)`；Windows 仍 embedded） |
| 退出 | control 退出**不**发送 shutdown；manager 常驻，直到显式关闭或系统退出 |
| 单实例 | Unix socket bind 即锁 |
| 崩溃 | manager 崩溃不杀 Java（维持 `kill_on_drop(false)`）；新 manager 通过 pid/start-time/workdir 接管 |
| 升级 | 新 control 连上旧 manager 继续用；需要换 manager 时显式 `stop-runtime`，新 control 拉起并接管孤儿进程 |
| 机器重启 | 打包安装提供 `cocktail-runtime.service` 独立启动；否则 control 启动时按需拉起并 reconcile |
| 开发/CI | `COCKTAIL_RUNTIME_EMBEDDED=1` 保留子进程模式，行为与现在一致 |

**风险与缓解**：

- 孤儿 manager 与版本漂移：manager 在 `Welcome` 上报版本与 build；不兼容时 control 返回明确错误并提示 `cocktail-runtime --shutdown` 后重启。
- 安装包多一个进程：打包脚本增加 runtime 二进制；文档说明"面板重启不影响服务器"。
- Windows 无 XDG 目录：pipe 名带用户 SID 哈希；日志落 `data/logs/runtime.log`，由 control 转发。

### 3.2 D9：特权模型（Accepted）

**选择**：manager 默认非特权；特权操作收敛到可选的 `cocktail-priv` capability broker。

**理由**：

1. TShark 抓包在 Linux 需要 `CAP_NET_RAW`，Windows 需要 Npcap；防火墙/nft/netsh 与踢连接需要 root/Administrator。把这些能力塞进 manager 等于整个管理器提权，攻击面不可接受。
2. 每次操作走 UAC/Polkit/sudo 无法自动化，不适合计划任务、多节点和无人值守。
3. 现有 `netops` 已经按"有权限才应用，否则只记录"降级；broker 是这条路径的自然延伸。

**模型**：

```rust
pub enum Capability {
    NetAdmin,   // 防火墙 / NAT 规则
    NetRaw,     // 抓包
    NetKick,    // 断开 TCP 连接
}
```

- Unit 声明 `requires_capabilities`；Allocator 过滤不具备能力的节点；激活时缺失：
  - `network` Unit → `Degraded(capability_missing)`，规则照记不落内核（保持现有行为）；
  - `capture` Unit → `Failed(CapabilityMissing)`，不允许假装成功。
- `cocktail-priv` broker：
  - Linux 以 systemd 服务或 file capabilities 运行；Windows 以 LocalSystem 服务运行，pipe ACL 只允许目标用户；
  - 只接受类型化操作，拒绝任意命令：`firewall.apply(ruleset)` / `firewall.clear()` / `capture.start(iface, filter, snaplen, duration, output)` / `capture.stop(id)` / `tcp.kick(ip, port)`；
  - 校验调用者 UID/SID、参数 schema、接口名、过滤器长度、输出路径；所有请求写审计；
  - 不提供 shell、不提供任意文件读写。
- 分阶段：P5 实现 broker；P5 之前保持现状（管理员启动 control 时可写防火墙），但 UI/诊断必须显示 `Capability` 状态，Capture 不发布。

**被否决的方案**：

| 方案 | 否决理由 |
|:---|:---|
| manager 默认 root/Administrator | 网络暴露面大，违背用户态边界 |
| 文件 capability 加在 manager 上 | 等于整体提权，任何 RCE 直接拿 `CAP_NET_ADMIN` |
| 每次 UAC/Polkit 提权 | 无法自动化，计划任务/多节点不可用 |
| 只在 Linux 支持抓包 | 与跨平台目标冲突 |


---

## 4. 对象模型

### 4.1 分层

```text
Group:mc-survival（成员聚合）
  ├── service:mc-survival
  │     ├── Allocation(replica=0, node=A, epoch=7, lease)
  │     │     └── UnitInstance(runtime=A, pid=…, invocation=…)
  │     └── Allocation(replica=1, node=B, epoch=2, lease)
  │           └── UnitInstance(runtime=B, pid=…)
  ├── network:mc-survival
  └── timer:mc-survival-backup
```

- **Unit**：逻辑资源与期望状态，全局唯一 ID；
- **Allocation**：一次放置决定；
- **UnitInstance**：节点上的实际运行体，归 runtime 管理；
- **Group**：只做聚合，无实体、无进程；
- **Node**：执行节点（本机或远端）；
- **Endpoint**：节点上的具体执行端点（本机 runtime / agent / 容器运行时）。

### 4.2 Unit 类型

| 类型 | 语义 | 生命周期 | 例子 |
|:---|:---|:---|:---|
| `service` | 长运行进程 | Active 持续 | Minecraft、code-server |
| `container` | 长运行容器 | Active 持续 | Docker/Podman 实例 |
| `capture` | 有 TTL 的抓包会话 | Active 持续，到期/手动结束 | TShark |
| `network` | 期望规则集 | 有状态，应用由 Job 完成 | 按实例的防火墙/NAT |
| `timer` | 定时触发 | Active(Waiting) | 备份定时器 |
| `group` | 聚合 | 派生子单元状态 | 一个 Minecraft 实例的整体 |

**明确排除**：

- `configuration`：配置应用是一次操作 → `Job::ApplyConfig`；
- `backup`：备份是一次操作 → `Job::Backup`；周期由 `timer` 触发；
- 一次性命令 → `Job::RunCommand`（不入 Unit 表）。

### 4.3 命名

| 概念 | 命名 | 示例 |
|:---|:---|:---|
| 单元 ID | `{name}`，kind 单独存字段 | `mc-survival` |
| 展示名 | `{name}.{kind}` | `mc-survival.service` |
| 聚合 | `Group` | `mc-survival.group` |
| 放置目的地 | `Node` / `Endpoint` | `node-a` |
| 网络封禁目标 | 保留现有 `Target` | `cidr/ip/prefix` |

> `target` 目前在 `netops.rs` 表示 CIDR 目标；Allocation 里又常被称作"执行目标"。本文档起，**聚合一律叫 Group，放置一律叫 Node/Endpoint**。

### 4.4 UnitSpec

```rust
pub struct UnitSpec {
    pub id: UnitId,
    pub kind: UnitKind,
    pub desired: DesiredState,          // Active | Inactive（声明意图）
    pub activation: Activation,         // Manual | RequiredBy | Timer | Group
    pub requires: Vec<UnitId>,          // 必要性依赖
    pub wants: Vec<UnitId>,             // 可选依赖
    pub after: Vec<UnitId>,             // 仅排序
    pub before: Vec<UnitId>,            // 仅排序
    pub conflicts: Vec<UnitId>,         // 互斥
    pub placement: Placement,
    pub resources: ResourceRequest,     // cpu/mem/disk/ports/slots
    pub executor: ExecutorSpec,         // Command | Container | Capture | Network
    pub restart: RestartPolicy,         // 从现 supervisor 迁移
    pub health: Option<HealthCheck>,
    pub ttl_secs: Option<u64>,          // capture 到期自动 deactivate
    pub replicas: u32,                  // 默认 1；>1 触发 fan-out
    pub anti_affinity: Option<String>,  // 同一 key 的副本不落同节点
    pub remain_after_exit: bool,        // oneshot 语义
    pub members: Vec<UnitId>,           // group 成员
    pub schedule: Option<ScheduleSpec>, // timer
    pub labels: BTreeMap<String, String>,
}

pub enum UnitKind { Service, Container, Capture, Network, Timer, Group }

pub enum Placement {
    Manual(NodeId),                     // 兼容现有 spec.node_id
    Any,                                // 交给分配器
    Selector(BTreeMap<String, String>), // 节点标签
}

pub struct ResourceRequest {
    pub cpu_millis: u64,
    pub mem_mib: u64,
    pub disk_mib: u64,
    pub ports: Vec<u16>,
    pub slots: u32,
}

pub struct ScheduleSpec {
    pub cron: Option<String>,           // 与 workflow::CronSpec 对齐
    pub every_secs: Option<u64>,
    pub unit: UnitId,                   // 触发目标单元
    pub action: JobAction,              // 触发什么
    pub on_overlap: OverlapPolicy,      // Skip | Queue | CancelRunning
}

pub enum ExecutorSpec {
    Command { bin: String, args: Vec<String>, cwd: String, env: Vec<(String, String)> },
    Container { image: String, args: Vec<String>, mounts: Vec<(String, String)>, network: String },
    Capture { iface: String, filter: String, ttl_secs: u64, output: String },
    Network { ruleset: String },        // 由 management 解析并 diff
}

pub enum HealthCheck {
    Process,                            // 进程存活
    Tcp { port: u16, timeout_secs: u64 },
    Http { url: String, expect: u16 },
    Command { bin: String, args: Vec<String>, interval_secs: u64 },
}
```

> Group 的 `members` 只表达聚合关系；**激活依赖仍由 `requires`/`wants` 表达**，避免两套语义。

### 4.5 Job

```rust
pub struct Job {
    pub id: JobId,
    pub unit: UnitId,
    pub action: JobAction,
    pub generation: u64,
    pub parent: Option<JobId>,          // fan-out 父作业
    pub replica: Option<u32>,
    pub aggregation: Option<Aggregation>,
    pub state: JobState,
    pub blocked_reason: Option<String>, // wait-deps | wait-capacity | waiting-user
    pub priority: u8,                   // 0 最高
    pub node: Option<NodeId>,
    pub allocation: Option<AllocationId>,
    pub idempotency_key: String,
    pub attempts: u32,
    pub max_attempts: u32,
    pub deadline: Option<DateTime<Utc>>,
    pub actor: Option<String>,
    pub result: Option<JobResult>,
}

pub enum Aggregation { All, Any, Quorum(u32), PartialOk }
```

`JobAction`：

| 动作 | 目标 | 幂等 |
|:---|:---|:---|
| `Activate` / `Deactivate` / `Restart` | Unit | 是（由 generation 栅栏） |
| `Backup` / `Restore` / `Prune` | Unit 的备份集 | Backup 是；Restore 只允许显式重试 |
| `ApplyConfig` | Unit | 是（内容 hash） |
| `RunCommand` | Unit / 实例 | 否（默认不自动重试） |
| `Place` / `Migrate` | Unit | 是（epoch 栅栏） |
| `Probe` | Unit / Job | 是 |

### 4.6 Unit 状态机

**长运行（service / container / capture）**

| 当前 | 事件 | 下一状态 | 子状态 |
|:---|:---|:---|:---|
| Inactive | activate | Activating | start-pre |
| Activating | 前置 Job 成功 | Activating | start |
| Activating | runtime ack running | Active | running |
| Activating | 失败 | Failed | failed |
| Active | 进程退出且策略重启 | Activating | backoff |
| Active | 进程退出且不重启 | Failed | exited |
| Active | deactivate | Deactivating | stop |
| Deactivating | 确认退出 | Inactive | dead |
| 任意 | 节点失联 | Unknown | lost |
| Unknown | 探测到仍在运行 | Active | running |
| Unknown | 探测到已退出 | Failed/Inactive | lost |

**oneshot（配置应用、备份）由 Job 表达，不进入 Unit 状态机。**

**Group 聚合规则**

| 条件 | Group 状态 |
|:---|:---|
| 所有 Required 子单元 Active | Active |
| 有 Required 子单元 Activating/Deactivating | Activating/Deactivating |
| 有 Required 子单元 Failed | Failed |
| 有 Required 子单元 Unknown | Unknown |
| 有可选（Wants）子单元失败，其余正常 | Degraded |
| 所有子单元 Inactive | Inactive |

**Timer**

| 当前 | 事件 | 下一状态 |
|:---|:---|:---|
| Inactive | 装载 | Active(Waiting) |
| Active(Waiting) | 到期 | 触发 Job，保持 Active(Waiting) |
| Active(Waiting) | 上次 Job 未结束 | 按策略 skip / queue / cancel |
| 任意 | 停用 | Inactive |

### 4.7 Job 状态机

```text
Queued ──deps ok──► Ready ──lease──► Leased ──dispatch──► Dispatched
   │                   │                                     │
   │                   └──cancel──► Cancelled                ├──ack──► Running
   │                                                          │          │
   └──generation bump──► Superseded                          │          ├──ok──► Succeeded
                                                             │          ├──err─► Failed
                                                             │          ├──timeout► TimedOut
                                                             └──node lost──► Unknown
Unknown ──probe: done──► Succeeded / Failed
Unknown ──probe: unknown + 非幂等──► 人工决策（不自动重试）
```

关键不变量：

1. **Job 成功 ≠ Unit Active**；Unit 状态以运行时观测为准。
2. **Unit Active ≠ 无 Job**：稳态下没有 Job，只有 Supervisor 与探针。
3. 每个 Unit 同时最多一个非终态"激活类"Job（per-unit 串行）；
4. `generation` 递增时，旧 Job 若未进入 `Running` 则直接 `Superseded`。

### 4.8 实例映射（P2 目标形态）

一个 Minecraft 实例 = 一个 Group：

```text
group:mc-survival
  members:
    service:mc-survival            # 进程/容器，真正运行服务端
    network:mc-survival            # 该实例的规则集
    timer:mc-survival-backup       # cron 04:00，action=Backup(unit=service:mc-survival)
```

- `group.desired = Active` → 激活事务拉入 `requires` 成员；EULA/Java 检查以 `ApplyConfig` Job 表达，并 `After` 服务启动；
- 备份 Job 的目标是 `service`/`group`，不产生 `backup` Unit；
- 删除实例 = Deactivate Group + 删除成员 + 释放 Allocation 与资源锁；
- 旧 `instances` 表在 P2 双写；`InstanceStatus` 与 Unit 状态映射：

| InstanceStatus | Unit 状态 |
|:---|:---|
| Created / Stopped | Inactive |
| Starting | Activating |
| Running | Active / Degraded |
| Stopping | Deactivating |
| Crashed | Failed |
| （无对应） | Unknown → facade 先映射为 Crashed 并附 `system_state` 字段 |

---

## 5. 依赖与调度

### 5.1 关系语义

| 关系 | 激活 | 排序 | 失败影响 | 跨节点 |
|:---|:---|:---|:---|:---|
| `Requires` | 拉入事务，依赖必须激活 | 不隐含 | 依赖失败 → 本单元 Failed | 支持；以 Job 终态为准 |
| `Wants` | 拉入事务，尽力激活 | 不隐含 | 依赖失败 → 本单元照常，记 degraded | 支持 |
| `After` | 不拉入 | 仅在同一事务内排序 | 不阻断（除非同时 Requires） | 需显式完成信号，否则禁止跨节点声明 |
| `Before` | 不拉入 | `After` 的反向 | 同上 | 同上 |
| `Conflicts` | 检查事务 | — | 默认拒绝新事务；`force` 时先停旧单元 | 支持，需全局锁 |

**重要**：`Requires` 不等于 `After`。EULA 检查与 Java 启动之间必须显式 `After`，否则两者会并行。

当前 `supervisor.rs` 的 `depends_on` 同时承担两件事，迁移时拆成 `requires` 与 `after` 两组。

### 5.2 事务构建

```text
build_txn(root):
  nodes = requires_closure(root) ∪ {root}
         ∪ {wants 中尚未 Active 的单元}
  if 任一节点 conflicts 与 nodes 相交: 拒绝（除非 force）
  edges = { dep → u | u.after 含 dep，且 dep、u ∈ nodes }
  if 存在环: 拒绝
  jobs = 为每个节点生成 Activate Job
  job_deps: Requires/Wants 边（只用于失败传播）+ After 边（用于排序）
  原子写入 store（一个 SQLite 事务）
```

- `Requires` 边**不参与排序**；需要顺序时必须显式 `After`。
- 已在 `Active` 的依赖：不再生成 Job，但其状态参与等待判定（`After` 中视为已满足）。

### 5.3 调度循环

```text
loop:
  wake on: job 完成 / 新事务 / timer / 节点心跳 / 周期 reconcile
  ready = jobs where state=Ready   // Ready: 所有 after 依赖已满足；requires 只参与失败传播
  for job in sort(ready, priority, created_at):
      if 并发超限(global / node / kind): continue
      if unit_lock 被占用: continue
      if resource_locks 不可得: continue
      if 需要放置 and 无 allocation:
          alloc = allocator.place(job)   // 见 §6
          if alloc is None: job -> Blocked(reason=wait-capacity); continue
      locks.acquire_in_order(job)
      journal.dispatch(job, allocation)  // 写前日志
      send(JobRun) to node
```

### 5.4 并发、锁与配额

| 机制 | 说明 |
|:---|:---|
| 全局并发 | `max_concurrent_jobs`，默认 16 |
| 节点并发 | 每节点 `max_jobs`，由节点能力协商 |
| 类型并发 | 例如备份默认每节点 1，抓包每节点 N |
| 单元锁 | 同一 Unit 的 Activate/Deactivate/Restart 串行 |
| 资源锁 | 端口、workdir、节点槽位；按 key 排序获取防死锁 |
| 配额 | 每用户/每 Unit 的 Job 速率与未完成上限，防止队列打爆 |

锁必须持久化（`resource_locks` 表），进程重启后按租约过期回收。

### 5.5 失败、重试、取消、超时

- **失败传播**：BFS 沿 `Requires` 边把后继 Job 标记 `Cancelled(dependency-failed)`；`Wants` 边不传播；
- **重试**：按 action 策略，指数退避 + jitter；`RunCommand` 默认不重试；`Restore` 仅显式重试；
- **取消**：`Cancelled` 为期望状态，向节点发 `JobCancel`；节点 ack 后进入 `Cancelled`，期间保持 `Cancelling` 防止重复派发；
- **超时**：`deadline_at` 由 reaper 扫描；超时先发取消，宽限期后标 `TimedOut`；
- **Unknown**：见 §7.3。

### 5.6 fan-out 父子 Job

多副本操作（如三节点抓包）由父 Job 展开：

```text
Job(parent, action=Activate, unit=capture:diag-123, replicas=3)
├── Job(child, replica=0, node=A)
├── Job(child, replica=1, node=B)
└── Job(child, replica=2, node=C)
```

父 Job 的结果由子 Job 按策略聚合：

| 策略 | 父 Job 成功条件 |
|:---|:---|
| `All` | 全部成功 |
| `Any` | 任一成功 |
| `Quorum(n)` | ≥n 成功 |
| `PartialOk` | 失败项可接受，结果中列出 |

取消父 Job 级联取消子 Job；子 Job 重试预算独立。

---

## 6. Allocation Manager

### 6.1 节点资源模型

从心跳扩展（`AgentUp::Heartbeat` 已有 nic/tcp，新增 capacity 字段）：

```rust
pub struct NodeCapacity {
    pub cpu_millis: u64,        // 逻辑 CPU * 1000
    pub mem_mib: u64,
    pub disk_mib: u64,
    pub slots: u32,             // 可调度实例槽位
    pub labels: BTreeMap<String, String>,
    pub taints: Vec<Taint>,
    pub allocatable: ResourceVector,  // 扣除已有分配
}
```

### 6.2 放置算法

```text
place(req):
  candidates = nodes.filter(
      ready && capacity >= req && labels 匹配 &&
      taints 可容忍 && 端口可用 && 反亲和不冲突)
  if candidates.empty: return None
  scored = candidates.map(score)   // spread 优先，其次 bin-pack，再做同机亲和
  node = max(scored)
  lease = reserve(node, ttl=60s, epoch=next_epoch(unit, replica))
  return Allocation{node, replica, epoch, lease}
```

| 策略 | 默认 | 说明 |
|:---|:---|:---|
| `Spread` | ✅ | 副本分散到不同节点 |
| `BinPack` | | 提高单机利用率 |
| `Manual(node)` | | 兼容现有 `node_id` |
| `AntiAffinity(key)` | | 同 key 不落同节点 |

### 6.3 租约与栅栏

- `Allocation.epoch` 每次新分配递增；节点拒绝低于当前 epoch 的命令；
- 激活期间租约续期；Job 终态或 Unit 停用后释放；
- `bound` 时写入 `unit_instances`（unit_id + replica + node），后续观测以该行为准；
- 节点失联：租约到期 → Allocation `lost` → 按重调度策略处理。

| 重调度策略 | 行为 |
|:---|:---|
| `Never` | 保持 Unknown，等人处理 |
| `OnFailure` | 仅失败时重新放置 |
| `Always` | 节点失联即重建（需操作确认） |

v1 只实现 `Never` / `OnFailure`，不做实时迁移。

### 6.4 单机直通

`LocalAllocator` 永远返回本机 + 无容量限制；`Placement::Manual("local")` 也走它。这样 P4 之前的行为与现在一致。

---

## 7. 持久化与崩溃恢复

### 7.1 存储选择

沿用 `data/cocktail.db`（SQLite WAL，`busy_timeout=15s`，r2d2 池）。新增表全部 `CREATE TABLE IF NOT EXISTS`，列变更走 `ensure_column`，与现有迁移风格一致。

高频 Job 更新策略：

- Job 状态表只保留当前值；
- 所有状态变更 append 到 `job_events`；
- `job_events` 按保留窗口（默认 30 天）滚动删除；
- 批量提交：同一事务内的多个 Job 更新合并一次写入。

### 7.2 Schema

```sql
CREATE TABLE IF NOT EXISTS units (
    id          TEXT PRIMARY KEY,
    kind        TEXT NOT NULL,
    name        TEXT NOT NULL,
    spec        TEXT NOT NULL,                  -- JSON UnitSpec
    desired     TEXT NOT NULL DEFAULT 'inactive',
    generation  INTEGER NOT NULL DEFAULT 0,
    node_id     TEXT,                           -- 手动放置时绑定
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS unit_state (
    unit_id       TEXT PRIMARY KEY,
    active_state  TEXT NOT NULL,                -- inactive|activating|active|deactivating|failed|unknown|degraded
    sub_state     TEXT NOT NULL DEFAULT '',
    healthy       INTEGER,                      -- NULL = 未知
    observed_at   TEXT,
    last_error    TEXT
);

-- 每个 replica 在某个节点上的实际观测；多副本时 unit_state 只做聚合
CREATE TABLE IF NOT EXISTS unit_instances (
    unit_id       TEXT NOT NULL,
    replica       INTEGER NOT NULL DEFAULT 0,
    node_id       TEXT,
    active_state  TEXT NOT NULL,
    sub_state     TEXT NOT NULL DEFAULT '',
    healthy       INTEGER,
    invocation_id TEXT,
    pid           INTEGER,
    observed_at   TEXT,
    PRIMARY KEY (unit_id, replica)
);

CREATE TABLE IF NOT EXISTS jobs (
    id              TEXT PRIMARY KEY,
    unit_id         TEXT,
    action          TEXT NOT NULL,
    generation      INTEGER NOT NULL,
    parent_id       TEXT,
    state           TEXT NOT NULL,
    priority        INTEGER NOT NULL DEFAULT 100,
    node_id         TEXT,
    allocation_id   TEXT,
    idempotency_key TEXT NOT NULL,
    attempts        INTEGER NOT NULL DEFAULT 0,
    max_attempts    INTEGER NOT NULL DEFAULT 3,
    deadline_at     TEXT,
    created_at      TEXT NOT NULL,
    started_at      TEXT,
    finished_at     TEXT,
    error           TEXT,
    result          TEXT,
    actor           TEXT,
    actor_role      TEXT,
    seq             INTEGER NOT NULL DEFAULT 0,
    UNIQUE (idempotency_key)
);

CREATE TABLE IF NOT EXISTS job_deps (
    job_id     TEXT NOT NULL,
    depends_on TEXT NOT NULL,
    kind       TEXT NOT NULL,                   -- requires|wants|after
    PRIMARY KEY (job_id, depends_on, kind)
);

CREATE TABLE IF NOT EXISTS allocations (
    id          TEXT PRIMARY KEY,
    unit_id     TEXT NOT NULL,
    replica     INTEGER NOT NULL DEFAULT 0,
    node_id     TEXT NOT NULL,
    epoch       INTEGER NOT NULL,
    state       TEXT NOT NULL,                  -- reserved|bound|released|lost
    lease_until TEXT,
    spec_hash   TEXT,
    created_at  TEXT NOT NULL,
    bound_at    TEXT,
    released_at TEXT,
    UNIQUE (unit_id, replica, epoch)
);

CREATE TABLE IF NOT EXISTS node_capacity (
    node_id     TEXT PRIMARY KEY,
    cpu_millis  INTEGER,
    mem_mib     INTEGER,
    disk_mib    INTEGER,
    slots       INTEGER,
    labels      TEXT NOT NULL DEFAULT '{}',
    taints      TEXT NOT NULL DEFAULT '[]',
    allocatable TEXT NOT NULL DEFAULT '{}',
    updated_at  TEXT
);

CREATE TABLE IF NOT EXISTS resource_locks (
    key         TEXT PRIMARY KEY,               -- port:25565 / workdir:<id> / unit:<id>
    job_id      TEXT NOT NULL,
    acquired_at TEXT NOT NULL,
    expires_at  TEXT
);

CREATE TABLE IF NOT EXISTS node_outbox (
    seq        INTEGER PRIMARY KEY AUTOINCREMENT,
    node_id    TEXT NOT NULL,
    payload    TEXT NOT NULL,
    created_at TEXT NOT NULL,
    acked_at   TEXT
);

CREATE TABLE IF NOT EXISTS job_events (
    seq     INTEGER PRIMARY KEY AUTOINCREMENT,
    at      TEXT NOT NULL,
    job_id  TEXT,
    unit_id TEXT,
    kind    TEXT NOT NULL,
    data    TEXT
);

CREATE INDEX IF NOT EXISTS idx_jobs_state   ON jobs(state, priority, created_at);
CREATE INDEX IF NOT EXISTS idx_jobs_unit    ON jobs(unit_id, created_at);
CREATE INDEX IF NOT EXISTS idx_alloc_node   ON allocations(node_id, state);
CREATE INDEX IF NOT EXISTS idx_outbox_node  ON node_outbox(node_id, seq);
CREATE INDEX IF NOT EXISTS idx_job_events_job ON job_events(job_id, seq);
```

> - `instances` 表不删除；P2 期间它由 Unit 适配器双写，作为回滚与兼容路径。
> - `node_outbox` 在 P1 仅建表；P1/P2 仍走现有 RPC 的请求-响应，P5 启用持久投递与重放。

### 7.3 Unknown 恢复流程

```text
control 启动:
  for job in jobs where state in (Dispatched, Running):
      mark Unknown
      send JobProbe{job_id, idempotency_key} to node
      等待窗口（可配置，默认 5s）
  probe 结果:
      done        → 落 Succeeded/Failed
      running     → 继续等待，恢复事件订阅
      not_found   → 依 action.retry_on_unknown 决定重试或保持 Unknown
```

节点侧：

- 以 `idempotency_key` 去重，持久化最近 7 天的执行结果；
- 收到重复 `JobRun` 直接回放结果，不重复执行；
- 所有会影响 Unit 的命令带 `generation` 与 `epoch`，低版本拒绝并回 `Stale`。

**非幂等动作**（`RunCommand`、`Restore`、部分抓包写入）在 `Unknown` 时默认不自动重试，必须人工确认或由策略显式开启。

---

## 8. 进程与 IPC

### 8.1 生命周期决策（D1 = 独立）

P2.5 已实现 Unix detached manager；Windows 仍走 embedded，具名管道留到后续。

```text
Linux:   $XDG_RUNTIME_DIR/cocktail/runtime-<deployment>.sock
         fallback: data/runtime.sock（XDG 不可写时）
Windows: 暂未启用（embedded + stdio pipe）
```

| 场景 | 行为 |
|:---|:---|
| control 启动 | 连接 socket；不存在则拉起 `cocktail-runtime --serve` |
| control 正常退出 | **不**停止 manager；Unit 继续运行 |
| control 崩溃 | manager 不受影响；恢复后重连并对账 |
| manager 崩溃 | 子进程成为孤儿；control 在自行拉起模式下重拉 manager，随后 reattach |
| 外部 manager（systemd） | control 只连接、不重拉；`systemctl restart cocktail-control` 不影响 Unit |
| 显式停止 | `cocktail-control stop-runtime`；写 stop marker 防止运行中的 control 复活 |
| 机器重启 | 打包安装由 `cocktail-runtime.service` 启动；否则 control 按需拉起 |
| 开发/CI | `COCKTAIL_RUNTIME_EMBEDDED=1` 回到 fork+exec + stdio pipe |

启动/安全细节：

- control 用 `--serve <socket>` 拉起 manager，stdin 为 null，stdout/stderr 追加到 `data/logs/runtime.log`，Unix `process_group(0)`，并以独立 task 回收子进程。
- manager 启动时清理 stale socket（能连上则拒绝启动），socket 文件 0600，父目录尝试 0700。
- P2.5 依赖文件权限（同用户）而不是 SO_PEERCRED/token；对端凭据校验与 per-user token 记入 P3 硬化。
- manager 拥有 `master.key`；control 握手 `runtime.info` 后拉取，失败回退本地文件。
- 事件改为进程级 broadcast，manager 可先后服务多个 control 连接。
- `cocktail-init --serve` 保留为兼容入口，只有 init 二进制的部署也能 detached。

### 8.2 帧格式

沿用现有约定：4 字节大端长度 + JSON body。新增握手与版本协商。

### 8.3 消息

| 方向 | 消息 | 说明 |
|:---|:---|:---|
| node→control | `Hello { node_id, token, protocol_version, capabilities }` | 建连 |
| control→node | `Welcome { protocol_version, resume_seq }` | 接受/拒绝 |
| control→node | `JobRun { job_id, unit_id, action, generation, epoch, spec, idempotency_key, deadline }` | 派发 |
| control→node | `JobProbe { job_id, idempotency_key }` | 崩溃恢复时查询 |
| control→node | `JobCancel { job_id }` | 取消 |
| control→node | `UnitRemove { unit_id, epoch }` | 移除 |
| node→control | `JobResult { job_id, state, error, observed }` | 终态/探测结果 |
| node→control | `UnitObserved { unit_id, replica, state, pid, health, invocation_id }` | 观测 |
| node→control | `Event { kind, unit_id, data }` | 日志/指标/进度 |
| node→control | `Heartbeat { capacity, usage }` | 容量 |
| node→control | `Ack { seq }` | 投递确认 |

### 8.4 投递语义

- control 侧 `node_outbox` 持久化；`seq` 单调递增；
- 节点按 `seq` 顺序应用，持久化 `last_applied_seq`；
- 重连后从 `last_applied_seq + 1` 重放；
- `JobRun` 以 `idempotency_key` 二次去重；
- 断线期间命令不丢，但超过 `deadline` 的 Job 在重放时直接回 `TimedOut`。

### 8.5 能力与提权（D9）

manager 默认以普通用户运行；需要特权的 Unit 通过能力声明与 broker 获取：

```text
Unit(spec.requires_capabilities=[NetAdmin])
   │
   ├── 节点能力匹配？── 否 ──► 激活失败 CapabilityMissing / network 降级
   │
   └── 是 ──► manager ──(本地 socket, 类型化请求)──► cocktail-priv
                                                     ├── firewall.apply
                                                     ├── capture.start/stop
                                                     └── tcp.kick
```

- `cocktail-priv` 是**可选安装**的独立进程；未安装时能力探测为不可用，manager 不尝试提权。
- broker 端只暴露固定操作与参数 schema，不做通用 exec；输出路径、接口名、过滤器都做白名单校验。
- 所有 broker 调用写审计（谁、哪个 Job、什么参数、结果），并进入现有审计链。
- `network` Unit 缺少 `NetAdmin` 时保持"记录但不下发"的现有降级；`capture` 缺少 `NetRaw` 时直接失败，避免产生空产物。
- `container.runtime` 不走 broker：由 operator 通过 docker 组/命名管道 ACL 授予，属于部署决策。

---

## 9. 代码结构

### 9.1 crate 依赖

```text
cocktail-control ──► cocktail-system ──► cocktail-unit
       │                  │
       │                  └──► cocktail-shared（协议/模型）
       │
       └──► cocktail-shared

cocktail-runtime（现 init）──► cocktail-unit + cocktail-management + cocktail-configuration
cocktail-agent ──► cocktail-runtime + cocktail-shared
```

规则：

- `cocktail-unit`：零 IO、零 tokio，可 property test；
- `cocktail-system`：UnitManager / Scheduler / Allocator / Journal，只依赖 `Store` / `Allocator` / `Transport` trait，不依赖 axum/rusqlite 具体实现；
- `cocktail-configuration`：文件、归档、配置 diff/apply；
- `cocktail-management`：进程、容器、网络、抓包、工作区；
- `cocktail-runtime`：节点侧执行器 + supervisor，唯一常驻二进制（与 agent 二选一）；
- `cocktail-agent`：远端节点封装。

> **Supervisor 的语义与策略由 `cocktail-system` 定义，具体实现落在 `cocktail-runtime`**。control 侧不链接进程/容器代码，只通过协议观测；这样 `system` 保持无 OS 依赖，可独立测试。

**不**拆出四个二进制；`configuration` / `management` 先是库，边界稳定后再考虑进程隔离。

> Cargo crate 名统一小写 kebab-case：`cocktail-unit`、`cocktail-system`、`cocktail-configuration`、`cocktail-management`、`cocktail-runtime`，不使用 `cocktail-Configuration` 这类大写形式。

### 9.2 现有模块去向

| 现位置 | 去向 | 处理 |
|:---|:---|:---|
| `supervisor.rs` | `unit::deps` + `cocktail-runtime::supervisor` | 依赖/顺序语义进 unit；重启/退避/日志轮转留 runtime |
| `workflow.rs` | `system::scheduler` 基础 | DAG/环检测/Cron/重试/审计链复用；workflow 变模板 |
| `instance/registry.rs` | `system::manager` 的 service 适配器 | 启动逻辑改为 Job；reconcile 读 `units`，reattach 保留 |
| 新增 `units.rs`（P2） | Unit Manager | Instance→Group 适配、状态投影、`/system/units` |
| `instance/runtime.rs` | `cocktail-runtime` 客户端 | 句柄归节点，control 只观测 |
| `init/registry.rs` | `cocktail-runtime::executor` | launch/adopt 保留；增加幂等表 |
| `cluster.rs` / `agent_runtime.rs` | `cocktail-agent` + 协议 | 补 outbox/ack/重放 |
| `netops.rs` | `management::network` + network Unit | 从全局 `apply_all` 改为按 Unit diff |
| `storage.rs` | Job 产物后端 | 保留 |
| `db.rs` | `system::store::sqlite` | 新增表，保留旧表 |

### 9.3 兼容策略

- 对外 `/api/v1/instances/*` 不变；内部改为 Group + service Unit；
- 长操作默认同步等待（保持现有 UI 行为），新增 `Prefer: respond-async` 返回 `job_id`；
- 新增 `/api/v1/system/*` 供新 UI 使用；
- 所有新行为由 `COCKTAIL_SYSTEM=off|on` 控制，默认 off 直到 P2 验收。

---

## 10. API 与权限

### 10.1 端点（提案）

| 方法 | 路径 | 权限 | 说明 |
|:---|:---|:---|:---|
| GET | `/api/v1/system/units` | `system.view` | 列表 + 状态 |
| GET | `/api/v1/system/units/{id}` | `system.view` | 详情 + 依赖 |
| POST | `/api/v1/system/units/{id}/activate` | `system.manage` | 返回 202 + job |
| POST | `/api/v1/system/units/{id}/deactivate` | `system.manage` | 同上 |
| GET | `/api/v1/system/jobs` | `system.view` | 过滤 unit/state |
| GET | `/api/v1/system/jobs/{id}` | `system.view` | 详情 + 事件 |
| POST | `/api/v1/system/jobs/{id}/cancel` | `system.manage` | 取消 |
| GET | `/api/v1/system/units` | `system.view` | Unit 列表（可 `?kind=`） |
| GET | `/api/v1/system/units/{id}` | `system.view` | 详情 + 状态 + 实例 |
| POST | `/api/v1/system/units/{id}/activate` | `start` | group/service 启动（走 Job） |
| POST | `/api/v1/system/units/{id}/deactivate` | `stop` | group/service 停止（走 Job） |
| GET | `/api/v1/system/allocations` | `system.view` | 放置视图 |

约定：

- 新增 `/system/*` 的写操作默认 **202 + job**，客户端轮询或订阅事件；
- 旧 `/instances/*` 写操作保持同步语义（内部等待 Job 终态，超时返回 202 + job）；
- 所有响应带 `Location: /api/v1/system/jobs/{id}`，便于统一追踪。

RBAC 新增 `system.view` / `system.manage`，加入 `ALL_PERMISSIONS`；内置角色：Owner/Admin 全量，Support 只读，Developer 只读 + 自己的 Job 取消，Observer 只读。

### 10.2 审计

- 每个 Job 记录 `actor` 与 `actor_role`；
- Job 终态写现有审计链（复用 `workflow::append_audit` 的哈希链）；
- 事件同时进入 `/api/v1/events/ws` feed。

---

## 11. 迁移路线

### P0 语义冻结（1–2 周）

- 评审并签字 D1–D10；
- 补全 Unit/Job 状态迁移矩阵与非法转移清单；
- 确定事件命名、错误码、日志字段；
- 产出本 RFC 的 v1.0。

**验收**：无未定义转移；D1 有明确结论。

### P1 Job 内核（2–3 周）

- 新建 `cocktail-unit`（Job/状态机/依赖图，纯逻辑）；
- 新增 `jobs` / `job_deps` / `job_events` / `resource_locks` 表；
- `Store` trait + SQLite 实现；
- 包装 `start_instance` / `stop_instance` / `backup` 为 Job；API 默认同步，支持 async；
- 幂等键、写前日志、control 重启后的 Unknown 探测；
- 特性开关 `COCKTAIL_JOBS=0` 可回退。

**验收**：

- 现有 e2e 全绿；
- 在 dispatch 前后 `kill -9` control，重启后 Job 能收敛到 Succeeded/Failed/Unknown；
- 重复请求同一幂等键只产生一个备份；
- 备份/启动失败不再留下无记录的半状态。

**回滚**：关开关即回旧路径；新表保留不影响旧逻辑。

**落地记录（2026-12-06）**：

- 新 crate `crates/cocktail-unit`：`Job` / `JobAction` / `JobState`、合法迁移校验、DAG 拓扑分层（Requires/Wants 不排序、After 才排序）、FNV 幂等键；26 个单测。
- 控制面 `jobs.rs`：新增 `jobs` / `job_deps` / `job_events` / `resource_locks` 表；写前日志、`Idempotency-Key` 头去重、控制面重启恢复（未派发 → Cancelled，执行中 → Unknown 后按实例状态收敛）。
- 已包装：实例 `start` / `stop` / `restart`、手动备份、调度备份/重启。
- 新增 API：`GET /api/v1/system/jobs`、`GET /api/v1/system/jobs/{id}`、`POST /api/v1/system/jobs/{id}/cancel`；P1 权限暂复用 `view` / `settings`。
- 开关：`COCKTAIL_JOBS=0` 回退旧路径；默认开启。
- 未做：事务 DAG 调度、异步派发/outbox、Unit/UnitState 表、Allocator、运行中 Job 的取消。
- 验证：`cargo test -p cocktail-unit` 26 通过；`cargo test -p cocktail-control --lib` 267 通过；`cargo fmt --check` 通过。E2E 脚本未在本机执行。


### P2 Unit Manager（3–4 周）

- `units` / `unit_state` / `unit_instances` 表；Instance → Group(service + network + timer) 适配；
- reconcile 从 instances 切换到 units；`reattach` 改为观测状态驱动；
- `/api/v1/instances` 变 facade；
- 补 system 只读 API。

**验收**：

- 创建/启停/重启/删除走 Unit；
- control 重启后状态不漂移，崩溃循环按策略退避；
- 旧 API 契约测试通过。

**落地记录（2026-12-12）**：

- 新增 `units` / `unit_state` / `unit_instances` 表（`unit_state` / `unit_instances` 对 `units` 级联删除）。
- `units.rs` 把每个 Instance 适配为四个 Unit：
  - `group:<id>`（members = service/network/timer）
  - `service:<id>`（runtime、core、port、workdir、node）
  - `network:<id>`（暂委托 netops 全局规则）
  - `timer:<id>`（backup_hour + 该实例的 schedules）
- `state.persist()` 在同一事务里写 instances 后同步 Units；`AppState::new()` 启动时回填，老库无需手动迁移。
- `reconcile_local` 的期望状态改为读取 `service:*` Unit；实例仅作为运行时投影提供状态。Unit 缺失时回退到实例字段，保证迁移期不会停止对账。
- Job 的 `unit` 引用改为 `service:<instance>`（P1 历史行的裸实例 ID 仍可解析）。
- `/api/v1/instances` 保持原契约；新增：
  - `GET /api/v1/system/units?kind=`
  - `GET /api/v1/system/units/{id}`
  - `POST /api/v1/system/units/{id}/activate`（group/service）
  - `POST /api/v1/system/units/{id}/deactivate`
- 插件铺路：Unit 的 `kind` / `spec` 是开放 JSON；本模块只清理 `group:/service:/network:/timer:` 前缀，`plugin.<id>` Unit 不会被适配器删除。插件可通过 system API 读取 Unit 与状态，后续可用同一套 id 引用。
- 验证：`cargo test -p cocktail-control --lib` 272 通过（新增 4 个 Unit 适配测试 + 1 个 API 测试）；旧实例 API 测试全部保留通过。

**P2 的边界**：

- Instance 仍是运行时与持久化的主数据，Units 是派生投影；完整反转（从 units 恢复实例）留到 P3。
- `network` Unit 尚未真正下发 per-instance 规则，`timer` 的触发仍由现有 scheduler 执行；它们先建立状态与身份。
- 插件目前只读 Unit，写插件 Unit 的 API 与权限模型留到插件阶段。

### P2.5 Runtime 独立化（1–2 周）

- `Transport` 双实现：pipe（embedded）与 UDS/named pipe（detached）；
- control 按需 detached 拉起 manager；单实例锁、版本/build 握手、优雅升级；
- manager 崩溃后的孤儿接管；
- 打包与文档更新（`cocktail-runtime` 二进制、可选 systemd/service）。

**验收**：

- 杀 control 后 Unit 继续运行，control 恢复后状态对账一致；
- 杀 manager 后 Java 继续运行，新 manager 能接管并恢复控制台；
- Windows 保持 embedded（named pipe 推迟到后续）；Unix detached 路径通过 smoke。
- embedded 模式下现有 e2e 全绿。

**回滚**：`COCKTAIL_RUNTIME_EMBEDDED=1` 回到旧行为。

**落地记录（2026-12-12）**：

- transport 双实现：`InitClient::from_parts` 抽象读写半连接，embedded 用 stdio pipe，detached 用 Unix socket；帧协议不变。
- 新二进制 `cocktail-runtime --serve <socket>`；`cocktail-init --serve` 作为兼容入口。manager 通过 `runtime.info` 握手版本，`runtime.shutdown` 显式退出。
- `runtime_host` 默认（Unix）连接 `$XDG_RUNTIME_DIR/cocktail/runtime-<deployment>.sock`（按 cwd/data 隔离）；目录不可写时回退 `data/runtime.sock`。不存在则拉起 manager（`process_group(0)`，日志 `data/logs/runtime.log`）。
- control 退出/崩溃不再停止 manager：`shutdown_init` 在 detached 模式下直接返回；显式停止用 `cocktail-control stop-runtime`。
- manager 崩溃/连接断开：control 自动重连并按需重拉（仅当 manager 由本 control 拉起）；外部 systemd 服务管理的 manager 不会被 control 重复拉起。`stop-runtime` 写 `runtime.disabled` 标记，防止运行中的 control 立刻复活它。
- 事件出口改为进程级 broadcast：一个 manager 可依次/并发服务多个连接，每个连接独立写事件。
- 打包：新增 `cocktail-runtime` 与 `cocktail-runtime.service`；控制面 unit 设 `Wants/After` 并固定 `COCKTAIL_RUNTIME_SOCKET=/run/cocktail/runtime.sock`。
- 验证：
  - `cargo test -p cocktail-init --lib` 22 通过（新增 serve 多连接测试）；
  - `cargo test -p cocktail-control --lib` 274 通过（新增 duplex transport 测试）；
  - 手工 smoke：杀 control 后 manager + `/bin/sleep` 子进程存活；重启 control 复用同一 manager 并 reattach；杀 manager 后自动重拉；embedded 模式健康检查通过。
- 边界：Windows 仍走 embedded（detached 返回 Unsupported）；systemd 打包用独立 runtime service，`systemctl stop cocktail-runtime` 只停 manager，不主动杀已有 Java 子进程；完整 stop-all 语义留给 P3。


### P3 资源类型通用化（3–4 周）

- network 规则按 Unit 管理（替换全局 `apply_all`）；
- backup 定时器变 Timer Unit；`configuration` 变 `ApplyConfig` Job；
- `workflow` 编译为 Job DAG，移除第二套执行器。

**验收**：同一调度器跑通定时备份、网络规则变更、工作流；删除实例时规则一并回收。

### P4 Allocator + 多节点（4–6 周）

- `node_capacity`、心跳容量、filter/score、lease/epoch；
- 手动放置兼容；fan-out 父子 Job；
- 节点失联处理与重调度策略。

**验收**：

- 双节点：按标签/反亲和放置；并发激活不重复占位；
- 杀掉节点后 Unit 变 Unknown，策略生效；
- 两节点抓包 mock 能部分成功并按策略汇总。

### P5 Capture + 特权 + 持久投递（4+ 周）

- capability broker 与提权边界；
- Capture Unit（TTL、产物归档）；
- agent outbox/ack 持久化与断线重放；
- Windows 对等验证。

**验收**：断网 5 分钟后重连，命令不丢不重；抓包在非特权模式下明确报错并提示所需 capability。

---

## 12. 测试策略

| 层级 | 内容 |
|:---|:---|
| 单元 | 状态迁移全矩阵（合法/非法）；DAG 属性测试（环、重复边、随机拓扑）；幂等键生成 |
| 集成 | 临时 SQLite；Job 重启恢复；锁获取顺序与死锁超时 |
| 崩溃注入 | feature `failpoints`，在 Queued/Leased/Dispatched/Running 各点杀进程，断言最终收敛 |
| 集群 | 双节点 harness：伪造 agent 或真实进程；断线重放；epoch 栅栏 |
| E2E | 扩展 `scripts/e2e_verify.sh` 与 `scripts/rbac_matrix.sh`；保留现有用例 |
| 兼容 | 旧 instance API 的 golden 请求/响应 |
| 性能 | 1k Unit / 10k Job 的调度延迟与 SQLite 写放大 |

---

## 13. 风险与开放问题

### 13.1 风险

| 风险 | 影响 | 缓解 |
|:---|:---|:---|
| D1 生命周期改动过大 | 高 | P1 先抽象 Transport 用 pipe；P2.5 切 socket；embedded 可回退 |
| 抽象税导致简单操作变慢 | 中 | 保留快速路径：健康探针、紧急停止直达 runtime |
| SQLite 写放大 | 中 | job_events 追加 + 状态表快照；批量事务；必要时独立 DB |
| 双调度器 | 高 | P3 前冻结 workflow 执行，只做只读 |
| 特权与用户态原则冲突 | 高 | D9 必须在 P0 定；capability broker，不默认提权 |
| Windows 语义差异 | 中 | P2.5 做 named pipe ACL + detached 拉起 spike；进程 adopt 复用现有实现 |
| 范围蔓延 | 高 | P1 单独可发布；Allocator 独立演进；capture 不进入 P0–P2 |

### 13.2 开放问题

1. Group 的成员是静态声明还是可由 API 动态增删？
2. Unit spec 是否允许用户编辑 YAML（复用现有 SpecYamlPanel）？
3. 备份产物是否也作为一种 Unit（`BackupSet`）来管理保留策略？
4. 多租户时 Unit 是否需要 namespace 前缀（Enterprise 再定）。
5. `cocktail-priv` 的 Linux 安装形态：systemd 服务、file capabilities，还是两者都支持？
6. 是否为 manager 提供 Windows 服务/MSI 选项（先于面板启动 Unit）？

---

## 14. 附录

### A. 非法转移（必须拒绝）

- `Inactive → Active` 直接跳转（必须经过 Activating）；
- `Active → Inactive` 跳过 Deactivating（除非进程已确认死亡）；
- `Succeeded/Failed/Cancelled → Running`；
- 低 `generation` 的 Job 操作高 `generation` 的 Unit；
- 低 `epoch` 的 Allocation 命令作用于已绑定的 UnitInstance。

### B. 与现有代码的对应

| 现有 | 行号/位置 | 备注 |
|:---|:---|:---|
| `startup_order` | `supervisor.rs:90` | 只处理依赖，不区分 After |
| `ServiceSupervisor::start` | `supervisor.rs:420` | 串行启动 |
| `ServiceState` | `supervisor.rs:251` | 可作为 node 侧 Unit 状态基础 |
| `execution_order` | `workflow.rs:308` | 分层拓扑，可复用 |
| `CronSpec` | `workflow.rs:351` | Timer Unit 复用 |
| `start_instance` | `instance/registry.rs:236` | 线性事务，P1 包装 |
| `reattach_running` | `instance/registry.rs:495` | P2 改为观测驱动 |
| init 注释 | `init/registry.rs:1` | placement 归属已定 |
| `AgentUp::Ack` | `shared/proto.rs:114` | 已有字段，补持久化 |
| 备份后端 | `storage.rs:8` | 保留 |
| 现有表 | `db.rs:100+` | 新增表不冲突 |

### C. 事件命名（提案）

```text
unit.activating / unit.active / unit.deactivating / unit.inactive
unit.failed / unit.unknown / unit.degraded
job.queued / job.ready / job.leased / job.dispatched
job.running / job.succeeded / job.failed / job.cancelled / job.unknown
allocation.reserved / allocation.bound / allocation.released / allocation.lost
node.online / node.offline / node.capacity_changed
```

### D. 修订记录

| 日期 | 版本 | 变更 |
|:---|:---|:---|
| 2026-12-06 | v0.1 | 初稿：对象模型、状态机、Schema、协议、路线 |
| 2026-12-06 | v0.2 | D1 定为独立 manager（按需 detached + embedded 兼容）；D9 定为 capability broker；新增 P2.5 |
| 2026-12-06 | v0.3 | P1 落地：cocktail-unit、Job 表、幂等包装、system jobs API、重启恢复 |
| 2026-12-12 | v0.4 | P2 落地：units/unit_state/unit_instances、Instance→Group 适配、reconcile 读 Unit、system units API |
| 2026-12-12 | v0.5 | P2.5 落地：socket transport、detached runtime manager、自动重连、runtime systemd unit、stop-runtime |
