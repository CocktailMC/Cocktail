# Cocktail 文档索引

本目录是 Cocktail Manager 的参考文档。所有事实以当前工作树代码为准；文档中的“可用 / 有缺陷 / 未验证”是状态标注，不是营销承诺。

## 文档地图

| 文档 | 读什么 | 主要读者 |
|:---|:---|:---|
| [../README.md](../README.md) | 项目定位、平台矩阵、能力总览、快速开始、已知限制 | 所有人（第一入口） |
| [./architecture.md](./architecture.md) | crate / 进程模型、启动链路、请求链路与鉴权、持久化、热接管、Unit/Job/Driver 状态机、插件宿主 | 开发、二次开发 |
| [./operations.md](./operations.md) | Linux/Windows 部署、环境变量全表、数据目录、备份恢复、升级回滚、日志与排障 | 运维、部署者 |
| [./security.md](./security.md) | 认证与会话、Cookie/CSRF、2FA、限流、加密、五档 RBAC、API Token 与插件 Token 边界、审计 | 安全评审、管理员 |
| [./units.md](./units.md) | Unit / Job / Driver 概念、driver schema、API 示例、当前限制 | 集成开发、平台开发 |
| [./api.md](./api.md) | API 认证头、错误码、端点分组表、WebSocket | 脚本与集成开发者 |
| [./development.md](./development.md) | 工具链、本地构建与运行、测试、lint、CI、打包、版本号与发布流程 | 贡献者、维护者 |
| [./feature-freeze.md](./feature-freeze.md) | AT-D 功能冻结日期、冻结范围、延期项、允许 / 禁止变更、例外流程、与 AT / BT 冻结关系 | 所有人（阶段口径） |
| [./acceptance.md](./acceptance.md) | AT-D 验收计划与矩阵、退出标准、已接受限制、Windows / Linux 差异、升级 / 迁移检查 | 验收、维护者、开发 |
| [./acceptance-report.md](./acceptance-report.md) | AT-D 验收执行结果、缺陷与结论（QA 维护；计划与结果分离） | 验收、维护者 |
| [./releases/26Q4.08.AT-D.01.md](./releases/26Q4.08.AT-D.01.md) | 目标版本发布说明：变更、已知问题、升级注意、AT-D 入口批准行；也是 Release 正文来源 | 所有人 |
| [../admin/README.md](../admin/README.md) | 管理端技术栈、脚本、代理、目录结构与页面清单 | 前端开发 |
| [../experimental/README.md](../experimental/README.md) | 未接线模块清单与接入约定 | 规划者、后续开发者 |

设计资料不属于实现文档：

- `.trae/documents/cocktail-system-rfc.md`、`cocktail-orchestration-roadmap.md` 等是 RFC / 路线图，**不代表当前实现**，引用前对照代码。
- `design/webui/brand-spec.md`、`design/edge-scroll/brand-spec.md` 是品牌规范；其中商业与发行轨内容不在代码中。
- `.review/doc-audit.md` 是文档事实审计快照（2026-12-13），供维护者核对；它的行号会随并发改动漂移，引用前重新定位。
- `design/logo-directions/` 是 2026-12 的新 logo 方向稿（待用户选定），不含产品实现信息。

## 阅读路径

### 新手：先把控制面跑起来

1. 读 [../README.md](../README.md) 的“定位”“平台与运行时支持”“快速开始”。
2. 用开发启动跑通控制面与 `admin/`（见 [../README.md](../README.md#快速开始)）。
3. 读 [./architecture.md](./architecture.md) 的“组件与进程模型”，理解 embedded / detached 两种运行时。
4. 需要安装到服务器时，转 [./operations.md](./operations.md)。

### 运维：部署、备份与排障

1. [./operations.md](./operations.md)：安装包、systemd 双服务、环境变量、数据目录。
2. [./operations.md](./operations.md) 的“备份与恢复”“升级与回滚”“日志与排障”。
3. [./security.md](./security.md)：默认监听、TLS 反代、Cookie Secure、密钥文件权限。
4. [../README.md](../README.md) 的“已知限制”：先确认问题是否已知。

### 开发：改代码与跑 CI

1. [./development.md](./development.md)：工具链、构建、测试、lint、CI。
2. [./architecture.md](./architecture.md)：模块边界、状态与失败语义。
3. [./units.md](./units.md) 与 [./api.md](./api.md)：Unit/Job 模型与 API 契约。
4. [../admin/README.md](../admin/README.md)：前端脚本、代理与页面组织。

### 安全评审：从边界开始

1. [./security.md](./security.md)：认证、授权、Token 边界与已知边界。
2. [./architecture.md](./architecture.md) 的“请求链路与鉴权”：中间件顺序。
3. [./api.md](./api.md)：公开路由、下载/WS 的 `?token=` 白名单。
4. `.review/doc-audit.md` 的 G 章（安全事实表）与 L 章（未验证项）。

### 验收 / 阶段：确认当前是否在冻结范围

1. [./feature-freeze.md](./feature-freeze.md)：冻结日期、冻结范围与延期项、允许 / 禁止的变更、例外流程。
2. [./acceptance.md](./acceptance.md)：验收矩阵（`ACC-XXX-NN`）、退出标准、Windows / Linux 口径与已接受限制。
3. [./acceptance-report.md](./acceptance-report.md)：Windows 本机验收结果、缺陷与结论（结果只在这里，不在计划里复制）。
4. [./releases/26Q4.08.AT-D.01.md](./releases/26Q4.08.AT-D.01.md)：本版本变更、已知问题、升级注意与批准行。

> 阶段口径：当前为 AT-D（目标 `26Q4.08.AT-D.01`），功能冻结自 2026-12-17 生效；该版本**尚未发布**。不要把 `experimental/` 模块、Docker / Podman 未实测路径或 Linux 未本地验证写成已通过。

## 文档维护约定

- **以代码为准**：命令、路径、环境变量名、权限词必须与代码一致；不确定就写“未验证”，不要猜测。
- **改代码同步改文档**：新增或变更路由、环境变量、权限词、数据目录、脚本命令时，必须在同一变更里更新对应文档。
- **区分状态**：能力描述使用统一口径——可用 / 有缺陷 / 仅后端 / 未接线（experimental）/ 未验证。`experimental/` 里的能力不得写进功能表。
- **过时标注方式**：整篇过时时在标题下写 `> 状态：过时（截至 YYYY-MM-DD），以代码与 <替代文档> 为准。`；局部过时时在段落前写 `> 过时（截至 YYYY-MM-DD）：...`，不要直接删除历史结论。
- **链接**：文档之间用相对路径互链（本目录内用 `./xxx.md`，根 README 用 `docs/xxx.md`），不写绝对路径。
- **日期**：使用 ISO 日期（YYYY-MM-DD）。
- **术语**：使用下方术语表；同一概念不要混用多种译名。

## 术语表

| 术语 | 统一中文 | 含义 |
|:---|:---|:---|
| Instance | 实例 | Minecraft 服务器实例，主数据在 `instances` 表，工作目录 `data/instances/<id>` |
| Unit | Unit（保留英文） | 通用被管对象：Minecraft 实例的**投影**（当前 `units` 是 `instances` 的只读投影，P3b 前不是主数据），或 process / container 服务 |
| Job | Job（保留英文） | 一次动作的执行记录与状态机（13 态），`jobs` 表 |
| Driver | 驱动（首现）→ Driver | 执行器类型：`process` / `container` |
| Schedule | 计划任务 | 定时执行 backup / restart / command 的持久化条目 |
| Runtime | 运行时 | 两种含义分开写：**运行时管理器** = `cocktail-runtime`（detached manager）；**实例 JRE** = `data/instances/<id>/runtime/jre` |
| Control plane | 控制面 | `cocktail-control` 进程/二进制 |
| Admin UI | 管理端 | `admin/` React 站点 |
| Node / Agent | 节点 / Agent | 远端节点用 `cocktail-agent` 连主控；本机节点 id 为 `local` |
| Panel settings | 面板设置 | `panel_settings` 表（名称、webhook、QQ 等） |
| Reattach / adopt | 热接管 / 认回 | 控制面重启后重新接管运行中的进程/容器 |
| Preflight | 预检 | 启动前的端口 / 磁盘 / EULA 检查 |
| Readiness | 就绪探针 | Unit 的 TCP connect 成功即视为就绪 |
| desired / observed | 期望状态 / 观测状态 | `units.desired` 与 `unit_state` |
| Overlay / export | 导出（世界） | 写 `data/exports/<instance_id>/`，不是备份；导出与下载都走此目录（随机后缀、24h 清理） |
| state.json | 兼容快照 / 计划任务存储 | 实例 / Unit / Job / 审计以 SQLite 为主；但 `schedules` 及 `next_run` / `enabled` 只存 `data/state.json`，必须备份，缺失或损坏会丢计划任务 |
| experimental | 未接线模块 | 位于 `experimental/`，不参与编译 |
| AT-D | 开发者验收测试 | 版本阶段 `AT-D`（Acceptance Testing Developer）；当前阶段，目标版本 `26Q4.08.AT-D.01`，验收对象是冻结范围 |
| Feature Freeze | 功能冻结 | 本项目自 2026-12-17 起冻结功能范围；冻结的是范围，不是缺陷修复，见 [feature-freeze.md](./feature-freeze.md) |
| ACC-XXX-NN | 验收项 ID | [acceptance.md](./acceptance.md) 中的检查项编号；结果在 [acceptance-report.md](./acceptance-report.md) 同名 case |
| Known issues / Upgrade notes | 已知问题 / 升级注意 | 发布说明的必需小节；非 DT 阶段发布说明源文件在 `docs/releases/<version>.md` |
