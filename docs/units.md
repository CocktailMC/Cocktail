# Unit / Job / Driver

> 事实基线：2026-12-17 工作树（AT-D），依据 `.review/doc-audit.md`（下称"审计"）B.4/D.4/M 章、`.review/修复报告.md` 与源码抽查；本轮 Windows 验收见 [acceptance-report.md](./acceptance-report.md)。
> 标注：**未验证** = 静态可见但本轮未实测；**有缺陷** = 可用但有已知边界问题。

## 1. Unit 是什么

Unit 是 Cocktail P3a 引入的**通用被管对象**，不限于 Minecraft：

- `kind`：生命周期类别，代码中定义 `service` / `container` / `capture` / `network` / `timer` / `group`，**当前 Driver 只实现 `service` 与 `container`**；其余 kind 可被 `UnitKind::parse` 解析，但 `validate_spec` 只接受 `process↔service`、`container↔container` 组合，其他组合创建返回 400（`unit_driver.rs:183-212`）。
- `driver`：执行器类型，当前有 `process` 与 `container`。
- `desired`：期望状态 `active` / `inactive`。
- 观测状态写在 `unit_state` / `unit_instances`（`active_state`、`sub_state`、`healthy`、`observed_at`、`last_error`、`pid` 等）。

### 与 Minecraft 实例的区别

| 维度 | Minecraft 实例 | 通用 Unit |
|---|---|---|
| 主数据表 | `instances` | `units`（实例会被投影进来，见下） |
| API 前缀 | `/api/v1/instances*` | `/api/v1/system/units*` |
| 创建入口 | 实例页/创建页 | Units 页或直接调 API（无 Driver 表单） |
| 内容 | 服务端 jar、世界、EULA、RCON 等 MC 语义 | 任意进程或容器，不含 MC 语义 |
| 生命周期 | control 领域模块直接管理 | Driver + Job + reconcile 管理 |

**重要现状**：`units` 表目前仍是 `instances` 的**只读投影**（B-17，审计确认仍存在，P3b 前设计如此）。因此 `PUT /system/units/{id}` 对实例投影返回 `unit is managed by an adapter`，不能用来改实例。

## 2. Driver schema

`GET /api/v1/system/unit-drivers` 返回两个 driver 及其 JSON Schema（`unit_driver::schema`），以接口返回为准；当前字段如下。

### 2.1 process（kind = service）

| 字段 | 必填 | 默认 | 说明 |
|---|---|---|---|
| `command` | 是 | — | 可执行文件/命令 |
| `args` | 否 | `[]` | 参数 |
| `workdir` | 否 | `data/units/<safe_id>` | 工作目录；建议**绝对路径** |
| `port` | 否 | `0` | 有值时启动前端口预检 + TCP readiness 探针 |
| `stop_mode` | 否 | `graceful` | `graceful` / `force` |
| `grace_secs` | 否 | `30` | 优雅停止预算，范围 1–3600；超时后补发 force |

### 2.2 container（kind = container）

| 字段 | 必填 | 默认 | 说明 |
|---|---|---|---|
| `image` | 是 | — | 镜像名 |
| `engine` | 是 | — | `docker` / `podman` |
| `command` | 否 | — | 覆盖容器命令 |
| `args` | 否 | `[]` | 参数 |
| `workdir` | 否 | — | **必须绝对路径**；相对路径会被当 bind mount（B-10，**未实测**） |
| `port` | 否 | `0` | 宿主端口 |
| `container_port` | 否 | `0` | 容器端口 |
| `memory_mib` | 否 | `0` | 内存限制 |
| `cpu_limit` | 否 | 无 | CPU 限制 |
| `env` | 否 | `{}` | 环境变量（明文） |
| `stop_mode` / `grace_secs` | 否 | `graceful` / `30` | 目前仅作控制面预算，运行时仍 `stop+remove`（**有缺陷**） |

容器名固定为 `cocktail-unit-<id 前 12>`。

## 3. 状态机

```text
desired: inactive ──activate──► active ──deactivate──► inactive
             │                      │
             └──── reconcile 观察 ───┘
observed(unit_state):
  inactive / activating / active / deactivating / failed / unknown
  healthy  : Option<bool>（有 port 时以 TCP 探针结果为准）
```

- **创建/更新语义**：`create` 或 `PUT` 时 `desired=active` 会真正触发 activate Job（B-15 已修，本轮抽查确认）；PUT 把 `desired` 从 inactive 改 active 同样触发。
- **运行中禁止热改 spec/node**：需先 `deactivate`；`desired` 变更本身允许（会触发对应 Job）。
- **停止语义**：默认优雅；`process` 超 `grace_secs` 后补 force；`container` 的 stop 失败保留 `failed` + last_error，不伪装 `inactive`（B-03 已修）；`DELETE` 默认 409/502，`?force=true` 才删并审计；真实容器未实测。
- **健康检查**：仅 TCP connect 成功（最多 5s，200ms 间隔），未就绪不写 `healthy`；无 HTTP/自定义探针。
- **自动重启**：reconcile 按 `UnitSpec.restart.policy`（`never`/`on-failure`/`always`，默认 `on-failure`，`max_attempts` 默认 3）指数退避 2/4/8…上限 60s，单周期最多 5 次；attempts 只在进程内存，控制面重启清零；崩溃循环不因单次“启动成功”清零 attempts，连续稳定存活 60s 才重置预算（显式 activate 重新获得预算）。
- **可观测性**：`GET /system/units/{id}/logs`（读 `data/logs/<safe_id>.console.log`，`tail` 1–2000，默认 200）；**无指标**（B-08 部分修复）。

## 4. Job

Job 是一次动作的执行记录，13 态：

`queued` → `blocked` / `ready` → `leased` → `dispatched` → `running` → `succeeded` / `failed` / `timed_out` / `cancelling` → `cancelled`；`unknown` 用于控制面重启后无法判定的残留；`superseded` 用于被新代际替换。

- 合法迁移表在 `crates/cocktail-unit/src/state.rs`，终态不可再迁移。
- **deadline**：`COCKTAIL_JOB_TIMEOUT_SECS` 默认 1800s，从创建时间起算（`deadline_at` 由 API 附加展示），超时 → `timed_out`。
- **取消**：`POST /system/jobs/{id}/cancel` 为 best-effort：置内存取消标志，watchdog 每 500ms 轮询；已在 `dispatched`/`running` 的 Job 收敛为 `cancelled`，并尝试停止 runtime 侧执行体（不改 desired）。
- **重试**：无自动重试；失败/超时后需重新发起动作。若 Job 为 `unknown`，必须换新的 `Idempotency-Key` 重试（后端会拒绝复用）。
- **幂等**：请求头 `Idempotency-Key`（可选）；同 key 重复请求会命中既有 Job。
- **恢复**：控制面重启后 `jobs::recover()` 把未完成 Job 收敛为 `cancelled`/`unknown`；`unknown` 不会自动重放。

## 5. API 调用示例

统一认证：脚本建议 `Authorization: Bearer $COCKTAIL_API_TOKEN`（机器 Token 跳过 CSRF）。若用会话 Cookie，写请求必须带 `X-Cocktail-CSRF`。

```bash
API=http://127.0.0.1:11011/api/v1
TOKEN=$COCKTAIL_API_TOKEN
AUTH="Authorization: Bearer $TOKEN"
```

### 5.1 查询模板与 Driver

```bash
curl -s -H "$AUTH" "$API/system/unit-templates"
curl -s -H "$AUTH" "$API/system/unit-drivers"
```

内置模板 4 个：`code-server`、`python-http`、`nginx-docker`、`nginx-podman`（以接口返回为准），用于快速创建。

### 5.2 创建 process Unit

```bash
curl -s -X POST "$API/system/units" \
  -H "$AUTH" -H 'Content-Type: application/json' \
  -H "Idempotency-Key: create-python-http-1" \
  -d '{
    "name": "python-http",
    "kind": "service",
    "driver": "process",
    "desired": "inactive",
    "labels": {"env": "dev"},
    "spec": {
      "command": "python3",
      "args": ["-m", "http.server", "8000", "--bind", "127.0.0.1"],
      "workdir": "/opt/cocktail/units/python-http",
      "port": 8000,
      "stop_mode": "graceful",
      "grace_secs": 30
    }
  }'
```

注意：`spec` 内容即 Driver 私有配置；`restart`、`resources`、`deps` 目前由后端使用默认值，不能通过创建接口设置。

### 5.3 启停

```bash
curl -s -X POST "$API/system/units/$UNIT_ID/activate"   -H "$AUTH"
curl -s -X POST "$API/system/units/$UNIT_ID/deactivate" -H "$AUTH"
```

### 5.4 动作（写 stdin / 容器 exec）

```bash
# 查看可用动作
curl -s -H "$AUTH" "$API/system/units/$UNIT_ID/actions"

# process：写入一行到 stdin
curl -s -X POST "$API/system/units/$UNIT_ID/actions/command" \
  -H "$AUTH" -H 'Content-Type: application/json' \
  -d '{"command":"status"}'

# container：容器内执行（未实测）
curl -s -X POST "$API/system/units/$UNIT_ID/actions/exec" \
  -H "$AUTH" -H 'Content-Type: application/json' \
  -d '{"command":"nginx -v"}'
```

### 5.5 日志与 Job

```bash
curl -s -H "$AUTH" "$API/system/units/$UNIT_ID/logs?tail=200"
curl -s -H "$AUTH" "$API/system/jobs?unit=$UNIT_ID&limit=20"
curl -s -H "$AUTH" "$API/system/jobs/$JOB_ID"
curl -s -X POST "$API/system/jobs/$JOB_ID/cancel" -H "$AUTH"
```

### 5.6 创建 container Unit

```bash
curl -s -X POST "$API/system/units" \
  -H "$AUTH" -H 'Content-Type: application/json' \
  -d '{
    "name": "nginx",
    "kind": "container",
    "driver": "container",
    "spec": {
      "image": "nginx:alpine",
      "engine": "docker",
      "workdir": "/opt/cocktail/units/nginx",
      "port": 8080,
      "container_port": 80,
      "memory_mib": 128
    }
  }'
```

容器路径**全部未实测**（本机无 Docker/Podman）：attach stdin、stop+remove、podman 兼容性、workdir 语义均需在真实环境验证。

## 6. 权限与审计

| 操作 | 权限词 |
|---|---|
| 读 Unit/Job/模板/Driver/日志/动作列表 | `view` |
| 创建/更新/删除 Unit、动作调用、取消 Job | `settings` |
| activate | `start` |
| deactivate | `stop` |

- 所有写操作写审计：`unit.create` / `unit.update` / `unit.delete` / `unit.action` / `unit.action.failed` / `job.cancel` 等（`handlers/system.rs`）。
- 无独立 Unit 权限词：沿用 `settings`（B-13，仍是 host RCE 面，**未修复**）。

## 7. 限制与已知问题

| 限制 | 现状 |
|---|---|
| 无 Driver 创建表单、无依赖图/时间线 | 仅只读 Units/Job 页（P7 未做） |
| `units` 是 instances 投影 | B-17 仍存在，实例不可经 Unit API 修改 |
| 容器 Unit 未实测 | attach/stop/podman/workdir 均**未验证** |
| 容器日志采集 | 无（B-08 部分修复） |
| 容器 stop 失败语义 | stop 失败保留 `failed` + last_error，不伪装 `inactive`（B-03 已修）；`DELETE` 默认 409/502，`?force=true` 才删并审计；**真实容器未实测** |
| 容器名 32 bit 前缀碰撞 | 未见修复（B-09） |
| 控制面重启后 Job 状态 | `cancelled`/`unknown` 收敛，`unknown` 需换 key 重试 |
| restart attempts | 仅进程内，重启清零；上限单周期 5 次 |
| `stop_mode` 对容器只是预算 | 运行时仍 stop+remove |
| Windows process Unit | 历史 100% 失败已修（`safe_instance_id` 路径安全化 + 单元测试）；AT-D 在 Windows 上做了 process Unit 生命周期验收，结果见 [acceptance-report.md](./acceptance-report.md)（以报告为准，不在本文预写“通过”） |

## 8. 相关文档

- 架构与状态机位置：[architecture.md](./architecture.md)
- 端点与错误约定：[api.md](./api.md)
- 部署与权限：[operations.md](./operations.md)
