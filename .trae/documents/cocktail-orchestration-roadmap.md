# Cocktail 通用服务管理与编排演进路线

| 项 | 值 |
|:---|:---|
| 状态 | Draft v0.2（P3a 已落地） |
| 日期 | 2026-12-12 |
| 前置 | `cocktail-system-rfc.md`（P1/P2/P2.5 已落地） |
| 目标 | 从"Minecraft 面板 + Unit 投影"演进为通用服务管理与编排系统 |

---

## 0. 三句话结论

1. **Unit 必须成为主数据**：现在的 `units` 是从 `instances` 推导的投影；只要 Instance 还是中心，系统就只能是 Minecraft 面板。
2. **行为差异必须收敛到 Driver**：Minecraft、code-server、Docker、抓包、网络规则的差异放进 Driver，而不是继续扩散到核心调度与 API。
3. **调度与放置要独立成子系统**：Job 日志已经有了，但还没有事务/DAG 调度、没有 Allocator；通用编排的分水岭在这里。

---

## 1. 现状盘点

| 维度 | 现状 | 通用化的阻碍 |
|:---|:---|:---|
| 数据模型 | `instances` 表存完整 `InstanceSpec` JSON，是主数据；`units` 由 `units.rs` 从实例快照推导（`group/service/network/timer`） | 新增非 Minecraft 资源没有归属；删实例会带走 Unit；`InstanceSpec` 自带 core/EULA/RCON/世界/玩家等 Minecraft 字段 |
| 执行 | `cocktail-init` 的 RPC 混装通用能力（process/container/files/http）和 Minecraft 能力（java/七z/RCON/备份/版本/世界） | 通用服务复用不到干净的执行原语；每加一种服务都要改 init |
| 调度 | P1 的 Job 只做写前日志与同步执行；`start_instance` 仍是直接函数调用 | 没有事务、依赖顺序、并行、失败传播、取消 |
| 放置 | `InstanceSpec.node_id` 手工指定；`nodes` 表只有心跳 | 没有 capacity/labels/taints/lease，无法多节点调度 |
| 协议 | Agent 用 `AgentDown::Apply/Stop/Command` 操作实例 | 远端只认识"实例"，不认识 Unit/Driver/Job |
| 插件 | WASM（Extism）与 .NET 插件可以贡献 UI、HTTP、事件订阅 | 插件不能提供 Unit 类型/Driver，无法扩展"管理什么" |
| UI | 实例页面 + 只读 Units API | 没有通用 Unit 控制台、Driver 表单、依赖图、Job 时间线 |
| 多租户 | 单用户 RBAC | 通用编排迟早需要资源归属与配额 |

**判断**：P1–P2.5 已经把"操作可追踪、运行时独立、Unit 状态可见"这三块地基铺好；下一步不是继续加 Minecraft 功能，而是**反转主数据并抽出 Driver**。

---

## 2. 目标架构

```text
                       ┌─────────────────────────────────────────┐
  React Admin ────────►│ cocktail-control                        │
                       │  API / Auth / Audit / UI                │
                       │                                         │
                       │  Unit Manager ──► Scheduler ──► Allocator│
                       │        │              │            │    │
                       │        └──── Job Journal (SQLite) ───┘    │
                       │  Driver Registry                        │
                       │    ├── built-in: process/container/...   │
                       │    ├── wasm: light drivers               │
                       │    └── dotnet: heavy drivers             │
                       └───────────────┬─────────────────────────┘
                                       │ UnitApply / JobRun / Observe
                       ┌───────────────▼─────────────────────────┐
                       │ cocktail-runtime (per node)             │
                       │  Executor: process / container / files  │
                       │  Supervisor: restart / health / logs    │
                       └───────────────┬─────────────────────────┘
                                       │ WebSocket (remote agents)
                       ┌───────────────▼─────────────────────────┐
                       │ cocktail-agent (remote nodes)           │
                       └─────────────────────────────────────────┘
```

### 2.1 职责边界

| 对象 | 负责 | 不负责 |
|:---|:---|:---|
| **Unit** | 期望状态、依赖、放置约束、Driver 选择 | 具体进程怎么起、怎么探活 |
| **Driver** | spec 校验、plan、activate/deactivate/observe、类型化 action、产物 | 依赖排序、并发、放置、审计 |
| **Job** | 一次具体收敛尝试 | 长期状态 |
| **Scheduler** | 事务、DAG、并发、锁、重试、失败传播 | 选哪个节点 |
| **Allocator** | 节点筛选、打分、lease/epoch | 任务先后 |
| **Supervisor（node）** | 进程/容器生命周期、重启、日志、健康采样 | 业务语义 |
| **Group** | 聚合状态 | 执行 |

**一句话**：核心只认识 Unit/Job/Driver 接口；Minecraft 是第一个 Driver，不是核心。

---

## 3. 关键设计

### 3.1 Unit 成为主数据

新的 `units` 表（在现有 P2 表上扩展）：

```sql
ALTER TABLE units ADD COLUMN driver TEXT NOT NULL DEFAULT 'minecraft';
ALTER TABLE units ADD COLUMN labels TEXT NOT NULL DEFAULT '{}';
-- spec 仍存 JSON，但拆成 core + driver_spec
```

`UnitSpec`（纯逻辑，放 `cocktail-unit`）：

```rust
pub struct UnitSpec {
    pub kind: UnitKind,          // service | container | capture | network | timer | group
    pub driver: String,          // minecraft | process | docker | code-server | netops | ...
    pub desired: DesiredState,
    pub deps: UnitDeps,          // requires/wants/after/conflicts
    pub placement: Placement,
    pub resources: ResourceRequest,
    pub restart: RestartPolicy,
    pub health: Option<HealthCheck>,
    pub replicas: u32,
    pub driver_spec: serde_json::Value, // 由 Driver 定义 schema
    pub labels: BTreeMap<String, String>,
}
```

- `kind` 描述生命周期类别，`driver` 描述行为实现；避免"每种服务一个 kind"的爆炸。
- 旧的 `service` Unit 回填 `driver = "minecraft"`。
- `driver_spec` 是 Driver 的私有契约，核心不解释。

### 3.2 Driver 抽象

Driver 是核心与实现之间唯一的扩展点：

```rust
#[async_trait]
pub trait UnitDriver: Send + Sync {
    fn id(&self) -> &str;
    fn kinds(&self) -> &[UnitKind];
    fn schema(&self) -> serde_json::Value;                 // 给 UI/校验用
    fn validate(&self, spec: &serde_json::Value) -> anyhow::Result<()>;

    async fn plan(&self, ctx: &DriverCtx, unit: &UnitSpec)
        -> anyhow::Result<Vec<PlanStep>>;
    async fn activate(&self, ctx: &DriverCtx, unit: &UnitSpec)
        -> anyhow::Result<Observation>;
    async fn deactivate(&self, ctx: &DriverCtx, unit: &UnitSpec)
        -> anyhow::Result<Observation>;
    async fn observe(&self, ctx: &DriverCtx, unit: &UnitSpec)
        -> anyhow::Result<Observation>;

    fn actions(&self) -> Vec<ActionDef>;                   // command/backup/players/...
    async fn invoke(
        &self,
        ctx: &DriverCtx,
        unit: &UnitSpec,
        action: &str,
        params: serde_json::Value,
    ) -> anyhow::Result<ActionOutcome>;
}
```

`Observation`：

```rust
pub struct Observation {
    pub active_state: String,
    pub sub_state: String,
    pub healthy: Option<bool>,
    pub pid: Option<u32>,
    pub metrics: serde_json::Value,
    pub detail: serde_json::Value,
}
```

执行位置分三档，接口一致：

| 类型 | 运行位置 | 适用 |
|:---|:---|:---|
| Built-in | control 或 runtime 进程内 | process/container/minecraft/netops |
| Wasm | 插件宿主（Extism） | 轻量 driver、第三方扩展 |
| Dotnet | .NET 插件宿主 | 需要 SDK/库的 driver |

`PlanStep` 由 Scheduler 转成 Job DAG；例如 Minecraft 激活计划：

```text
ApplyConfig(EULA/Java/属性) ──► StartProcess ──► WaitHealthy
        │                              ▲
NetworkRules ──────────────────────────┘（仅排序）
```

### 3.3 调度：事务而非函数调用

P4 把 `cocktail-unit::graph` 接进真实调度器：

- `POST /system/units/{id}/activate` 返回 `202 + transaction_id`；
- 事务构建：`Requires` 闭包 + `Wants` + `After` 边；`Conflicts` 拒绝；
- 独立任务并行，`After` 才等待；
- per-unit 串行、端口/工作区锁、全局/节点/类型并发上限；
- 失败沿 `Requires` 传播；`Wants` 只降级；
- 父 Job（fan-out）按 `All/Any/Quorum/PartialOk` 聚合；
- 漂移由 reconcile 生成 Job，而不是直接调 Driver。

### 3.4 放置：Allocator 独立

P5 接通：

- 心跳扩展 `NodeCapacity { cpu/mem/disk/slots/labels/taints }`；
- 筛选（就绪/容量/标签/端口/反亲和）→ 打分（spread/binpack）→ lease（TTL/epoch）；
- `Unit → Allocation(replica, node, epoch) → UnitInstance`；
- 节点失联按 `Never/OnFailure/Always` 处理；v1 不做在线迁移；
- 手动放置 `Placement::Manual(node)` 兼容现有 `node_id`。

### 3.5 协议通用化

Agent 协议从"实例"升级为"Unit/Job"：

```text
UnitApply { unit_id, generation, driver, spec, allocation, action }
UnitObserve { unit_id, replica, state, pid, health, metrics }
JobRun { job_id, unit_id, action, params, idempotency_key, deadline }
JobResult { job_id, state, ... }
```

Minecraft driver 初期可继续复用 `process.*` RPC；协议层只增加 Unit 外壳，避免一次性重写远端。

### 3.6 存储反转与兼容

| 阶段 | 主数据 | instances 表 | `/instances` API |
|:---|:---|:---|:---|
| 现在（P2.5） | instances | 读写 | 原生 |
| P3a | 新通用 Unit 用 units；Minecraft 仍 instances | 读写 | 原生 |
| P3b | units | 只写兼容投影 | facade（由 Unit 组装） |
| P3c | units | 只读/移除 | facade（弃用警告） |

关键原则：**任何时刻只有一个写主**。P3a 用 feature flag 控制新 Unit 的写入；P3b 才切换 Minecraft。

### 3.7 插件即 Driver 提供者

插件清单扩展：

```json
{
  "id": "code-server",
  "unitKinds": [
    {
      "kind": "service",
      "driver": "code-server",
      "schema": "schema.json",
      "entry": "on_unit_action"
    }
  ],
  "permissions": ["units.driver", "controlplane.units.read", "ui.contribute"]
}
```

- 插件只实现 `validate/plan/activate/observe/actions`，不接触调度器内部；
- Driver 调用运行时/控制面 API，权限按 manifest 收窄；
- UI 按 `kind + driver` 注入表单与面板；
- WASM 优先，重型 SDK 用 .NET；
- 签名与来源校验在 P6 再补。

### 3.8 API 与 UI

新 API 以 Unit 为中心：

```text
GET    /api/v1/system/units
POST   /api/v1/system/units
PUT    /api/v1/system/units/{id}
DELETE /api/v1/system/units/{id}
POST   /api/v1/system/units/{id}/activate
POST   /api/v1/system/units/{id}/deactivate
GET    /api/v1/system/units/{id}/actions
POST   /api/v1/system/units/{id}/actions/{action}
GET    /api/v1/system/transactions/{id}
GET    /api/v1/system/jobs/{id}
```

UI：

- **Units** 通用列表/详情/操作；
- **Driver 表单**：由 `schema()` 渲染；
- **依赖图** 与 **Job 时间线**；
- **Templates/Catalog**：Minecraft、code-server、Docker 作为模板；
- Minecraft 页面退化为模板视图，不再独占首页。

---

## 4. 演进阶段

### P3a：Unit-first 地基 + Process / Container Driver（2–3 周）

- `units` 增加 `driver`/`labels`；新增通用 `UnitSpec`；
- 通用 Unit CRUD（非 Minecraft），状态/Job 走现有内核；
- `process` Driver：command/args/cwd/env/ports/health/restart；
- code-server 作为模板跑通（不创建 Instance）；
- `/instances` 不动，Instance 仍写 instances 表。

**验收**：创建/启动/停止 code-server Unit；重启 control 后状态与进程保持；实例 API 全绿。

**落地记录（2026-12-12）**：

- `cocktail-unit` 新增通用 `UnitSpec`（kind/driver/desired/deps/placement/resources/restart/labels/driver_spec），29 个单测。
- `units` 增加 `driver`/`labels`，现有行回填 `minecraft`；适配器 Unit 继续写 `minecraft`。
- 新增通用 Unit CRUD：`POST/PUT/DELETE /api/v1/system/units`，以及 `unit-templates`、`unit-drivers`、`actions`。
- 实现 `process` Driver：command/args/workdir/port，launch/stop/observe，`command` action；停止使用 Force。
- 实现 `container` Driver：docker/podman 按 Unit 选择、镜像自动拉取、端口映射、env、cpu/mem、`exec` action；容器名 `cocktail-unit-*` 幂等。
- 通用 Unit 的期望状态/观测写入 `units`/`unit_state`/`unit_instances`；control 重启后通过 runtime 的 `process.lookup` + pid/workdir 重新 adopt。
- reconcile 每 10s 对通用 Unit 做 reattach 与期望状态对齐；不自动拉起崩溃进程。
- 顺手修复备份快照 ID 只到毫秒导致同毫秒覆盖的 flake（加随机后缀）。
- 验证：control 280 测试、unit 29 测试全绿；手工用 Python HTTP server 作为 process Unit，验证启动、control kill 后重启 reattach、停止、删除。容器 Engine 本机不可用，容器路径以 CRUD/校验测试为准。
- 未做：真实 code-server 二进制（本机未安装）、健康检查、自动重启、容器/远程 Driver、Unit 写主反转。


### P3b：Minecraft Driver 抽取 + 存储反转（3–4 周）

- `minecraft` Driver 封装现有 `instance` 逻辑；
- 实例创建/更新写 `service` Unit（driver=minecraft），instances 变为兼容投影；
- `/instances` 由 Unit 组装，读主数据来自 units；
- EULA/RCON/世界/玩家/备份变成 Driver actions；
- 旧实例数据自动迁移。

**验收**：Minecraft 全流程由 Unit 驱动；删 instances 行不影响运行；旧 API 契约测试通过。

### P3c：Network/Timer/Capture Driver 化（2–3 周）

- `netops`、`cron`、`tshark` 变成 Driver；
- 删除实例时依赖规则/timer 一起回收；
- `units` 单写主生效，instances 表只读或移除。

**验收**：非 Minecraft Unit 与 Minecraft Unit 共用同一套生命周期。

### P4：Scheduler 与事务（3–4 周）

- 事务构建、DAG、并行、锁、重试、取消、失败传播；
- 异步 202 + transaction/job 查询；
- reconcile 生成 Job。

**验收**：启动事务中的独立检查并行；`After` 顺序正确；崩溃后 Job 收敛。

### P5：Allocator 与多节点（4–6 周）

- 节点容量/标签/租约/epoch；
- 多副本与反亲和；
- Agent UnitApply/Observe/JobRun 协议；
- 节点失联策略。

**验收**：双节点放置、节点故障、并发激活不重复占位。

### P6：插件 Driver（4–6 周）

- 插件 manifest 声明 `unitKinds`；
- WASM/.NET Driver 生命周期；
- 权限、UI schema、事件；
- 第三方 code-server/Docker 模板。

**验收**：不重启 control 安装插件后创建其 Unit。

### P7：通用控制台与模板（3–4 周）

- Units 控制台、Driver 表单、依赖图、Job 时间线；
- 模板/目录；
- Minecraft 页面改为模板视图；
- 可观测性/审计补齐。

**验收**：新用户无需知道 "Minecraft" 即可管理一个服务；Minecraft 用户路径不退化。

---

## 5. 不做什么

- 不做 Kubernetes 替代品：不引入 API Server/etcd/CRD、不做集群级实时迁移。
- 不做通用约束求解器：放置先 filter + score。
- 不发明新的 Unit DSL：继续 JSON spec + YAML 导入。
- 不允许插件直接调用调度器/数据库：只走 Driver 接口与受限 API。
- 不在 P3 就重写 Agent 协议：先加 Unit 外壳，Minecraft 复用 process RPC。
- 不做多租户（Enterprise 阶段再议）。

---

## 6. 风险

| 风险 | 影响 | 缓解 |
|:---|:---|:---|
| 双主数据漂移 | 高 | 每阶段只有一个写主；feature flag；对账测试 |
| Driver ABI 反复 | 中 | 先 built-in 后插件；schema 版本化 |
| 抽象税 | 中 | Minecraft 快速路径保留；Driver 可直通 runtime |
| 插件安全 | 高 | 权限收窄、签名、能力声明；先内置 |
| UI 复杂度 | 中 | kind/driver 分层；模板 |
| 范围蔓延 | 高 | P3a 单独可发布；每阶段有验收与回滚 |

---

## 7. 建议的第一个切片（P3a）

1. `cocktail-unit` 定义通用 `UnitSpec`（driver + driver_spec + 依赖/放置/健康）；
2. `units` 表加 `driver`/`labels`，回填 `minecraft`；
3. 新增 `unit_registry`：通用 Unit CRUD，不依赖 instances；
4. 实现 `process` Driver：
   - launch/stop 复用 runtime 的 `process.*`；
   - observe 读取 pid/状态；
   - restart/health 复用现有 supervisor 逻辑；
5. `/system/units` 增加 POST/PUT/DELETE/actions；
6. 用 code-server 模板做端到端验收；
7. `/instances` 与现有测试保持全绿。

**P3a 的验收标准**：

- 不创建 Instance 也能创建/启动/停止一个 service Unit；
- control 重启后 Unit/进程保持并可 reattach；
- Unit 的 activate/deactivate 产生 Job 记录；
- Minecraft 全部旧测试通过；
- `cargo test` / `fmt` / `clippy` 干净。

---

## 8. 开放问题

1. Minecraft Driver 先内置，还是直接做成插件？（建议先内置，P6 再外置）
2. Driver schema 用 JSON Schema 还是自定义轻量 schema？（建议 JSON Schema 子集）
3. 模板/目录是否内置在 control，还是插件提供？
4. 多租户 Unit 命名空间（Enterprise 再定）。
5. Agent 协议切换节奏：P5 一次性切，还是 Unit 外壳 + 旧 Apply 并存？
6. 是否允许用户直接编辑 Unit YAML？（建议允许，但需 schema 校验）

---

## 9. 现有代码映射

| 现有 | 演进后 |
|:---|:---|
| `instance/model.rs` / `InstanceSpec` | `minecraft` Driver 的 driver_spec；实例变 facade DTO |
| `units.rs` 的 Instance→Group 适配 | Unit Manager 的 `minecraft` 适配器；通用 Unit 不再推导 |
| `instance/registry.rs` | `minecraft` Driver 实现；reconcile 由 Unit Manager 调用 |
| `init/process.rs`、`container.rs` | Runtime 执行原语，供 process/container Driver 使用 |
| `jobs.rs` | Job 内核 + Scheduler 执行器；API 不改 |
| `supervisor.rs` | node 侧 Supervisor；重启/健康下沉 |
| `cluster.rs` / `agent_runtime.rs` | UnitApply/Observe/JobRun 协议 |
| `plugin_bridge.rs` | Driver 注册表与插件 Driver 宿主 |
| `system.rs` / `App.tsx` | Units 控制台 + Driver 表单/模板 |
