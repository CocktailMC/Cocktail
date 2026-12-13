# Experimental / 未接线代码

本目录存放**已实现、带单测，但当前产品没有任何调用点**的模块。它们曾经放在
`crates/cocktail-control/src/` 下参与编译，容易被误读为"已具备的能力"（评审报告 D-05/D-12/D-13/D-14）。

移动到这里的目的：

1. 缩小控制面的编译面积与安全审计面；
2. 让测试统计只反映"可达代码"；
3. 保留设计资产，未来若要接线（P6/P7 或 Enterprise 阶段）可以直接搬回。

## 模块清单与现状

| 文件 | 原本要实现的能力 | 现状 / 接线条件 |
|---|---|---|
| `rbac.rs` | 自定义角色、继承、临时授权、API Key、设备会话、密码策略 | 实际鉴权是 `auth.rs` 的硬编码五档；接线前需要先统一权限词表与路由映射（见评审 D-06） |
| `identity.rs` | OIDC / LDAP / SSO、JWT(RSA) 校验、group→role 映射 | 无路由/配置/UI；按 `项目方案.md` 属 Enterprise Phase 4。含自实现 RSA，接线前必须换成熟 crate（D-04） |
| `workflow.rs` | 工作流 DAG、校验、拓扑执行顺序 | 无执行器、无 API、无 UI；`openapi.rs` 曾虚构 `/workflows` 端点 |
| `backup.rs` | 内容寻址去重备份、快照链 | 真实备份是 `cocktail-init/src/files.rs` 的 zip；P3a 记录里"备份 ID 冲突修复"曾落在此文件，未生效（A-09） |
| `storage.rs` | S3 / WebDAV / rclone 后端、placement / migration / drain | 无配置入口、无路由；当前仅本地 zip 备份 |
| `metrics.rs` | Prometheus Registry / AlertEngine / HealthReport | 真实指标是 `instance/metrics.rs` 的时间序列；无 `/metrics` 端点 |
| `ops_extra.rs` | 2FA 恢复码、通知 fanout、带签名重试的 Webhook 投递 | 恢复码未接线；崩溃 Webhook 仍是 best-effort（A-17） |
| `diagnostics.rs` | 崩溃分类（OOM/端口/Java 版本/Mod 冲突…） | 只在测试中使用；UI/API 无崩溃诊断入口 |
| `i18n.rs` | 服务端中英文键表 | handlers 全部硬编码中文；前端无消费方 |
| `openapi.rs` | 75 条端点的 OpenAPI 3.0 文档 | 未注册路由，约 20 条端点不存在，且未覆盖 Unit/Job；接线必须改为从真实路由表生成（D-14） |

## 约定

- 这里的文件**不参与编译**，也不计入 `cargo test`；搬回时请一次性接线路由、权限、UI 与测试。
- 新增"未接线"实现请直接放这里，不要放回 `src/`。
- 每个模块搬回前必须：
  1. 确认有真实调用方（API/UI/其它模块）；
  2. 在 README / 架构文档中标注状态；
  3. 安全敏感模块（identity/rbac）先做安全评审。
