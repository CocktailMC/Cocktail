# AT → BT-D 准入评估

2026-12-19 · [26Q4.08.AT.03+B61](releases/26Q4.08.AT.03.md) · [539ca2e](https://github.com/CocktailMC/Cocktail/commit/539ca2ebe41727dc2dee0dfb5b608e0a0e9ac3cb)

**建议有条件进入 BT-D，限隔离环境开展开发者稳定性测试。** 现有证据支持启动测试，尚不足以支持公开 Beta、生产升级或高可用承诺。依据[版本规范 §5.4–5.5](https://github.com/CocktailMC/docs/blob/main/versioning.md)，长稳、恢复、容器和 Agent 等属于 BT-D 的测试目标。本次仅评估，未变更版本或发布。下列复验要求为本次建议，原 AT 授权范围见[验收报告](acceptance-report.md)。

## 当前提交的证据

| 检查 | 结果 | 边界 |
|---|---|---|
| [推送检查](https://github.com/CocktailMC/Cocktail/actions/runs/50461838871)及[手动发布](https://github.com/CocktailMC/Cocktail/actions/runs/50461841611) | Rust、Windows、Admin、WASM、数据库检查通过。手动发布完成 Windows zip、Linux 包和 GitHub Release | 打包成功不能证明安装和回滚可用 |
| [Linux E2E](https://github.com/CocktailMC/Cocktail/actions/runs/50461838873) | 138 项通过，0 失败，含旧库启动、原数据保留。ACC-RBAC-03 权限矩阵另有 100 项通过，0 失败 | 仍需真实部署、跨版本接管及最小权限业务场景 |
| [数据库集成](https://github.com/CocktailMC/Cocktail/actions/runs/50461841611/job/155704027952) | PostgreSQL、MySQL 各通过 1 项 | 同提交未跑物理主备。此前 [PostgreSQL 19](acceptance-evidence/postgres19-20261219.txt) 与 [MySQL 8.4](acceptance-evidence/mysql84-20261219.txt) 记录仅作历史参考 |
| Windows 本地 | 管理端 lint 和构建通过，发布脚本 28/28、安装脚本 18/18 | 脚本单测不覆盖在线安装 |
| Windows Rust 测试 | control、init、shared、unit 合计 293 通过，0 失败，3 忽略 | 并行编译遇到分页文件不足，改用 `cargo test -j 1 --locked --offline -p cocktail-control -p cocktail-init -p cocktail-shared -p cocktail-unit` 通过。外部数据库覆盖见上表 |
| [Windows 隔离矩阵](acceptance-evidence/btd-entry.json) | 33 项通过、0 项失败、24 项跳过，277/277 断言通过 | 复用 AT-D 基线，未覆盖全部稳定性目标 |

复验时在仓库根目录执行 `cargo build --locked -p cocktail-control -p cocktail-init` 并构建管理端，再运行以下 PowerShell 命令。首次默认路径指向旧 AT.02，已排除该轮。有效轮次为 `20261219-161716-85d49c`，健康接口确认 AT.03。

```powershell
python scripts/acceptance_atd.py --control "$PWD/target/debug/cocktail-control.exe" --init "$PWD/target/debug/cocktail-init.exe" --work-root "$PWD/.tmp/btd" --artifact-dir "$PWD/.tmp/btd/at03"
```

跳过项保留脚本原判。ACC-ENV-02、ID-04、PLUG-02 另有 CI 检查，INSTALL-01/02 和 LINUX-01/02 仅按上表认定打包与 Linux 测试范围。DOCS-03 有发布脚本和发布结果，DOCS-01/04 尚需发布前通读核对。其余专项见下表。

## BT-D 首轮验证顺序

2026-12-19 更新：[Windows Docker Desktop 实测](acceptance-evidence/btd-docker-windows.md)中 B63 从临时目录运行报 Windows 错误 5，普通目录下实例挂载相对路径失败。本地修复版已通过 Docker 实例与 Unit 各两轮生命周期复测。Windows Podman 仍待验证。

[WSL2 Linux 实测](acceptance-evidence/btd-docker-linux.md)中，本地修复版通过 Docker 和 Podman 引擎归属、指定引擎缺失、Podman 短镜像名离线启动和实例控制台日志检查。下表记录准入时的基线。

沿用[验收计划 §15](acceptance.md)和[上轮延期表](acceptance-report.md)。下表列出建议责任方与复验标准。未取得实测记录的能力继续标为未验证。

| 优先顺序与责任方 | 范围及当前缺口 | 复验标准 |
|---|---|---|
| 1 运维、数据库 | 升级、恢复、调度（LIM-09/15）。AT.03 新增 Runtime 握手，真实部署回滚、MySQL 物理主备仍缺证据 | 在副本上验证旧 Runtime 拒接和成套升级，再用旧程序恢复同一时间点的库、密钥和文件。比对实例、任务及备份，检查重启后调度无重复执行。分别记录两种数据库的物理切换及写入一致性 |
| 2 运行时 | 崩溃恢复、多实例、性能及长稳（LIM-20）。[实例重启](../crates/cocktail-control/src/instance/registry.rs#L2308)仍固定等待 2 秒 | 仅用可丢弃实例，限制试验时长和资源。记录重复崩溃次数、手动停止效果、并发启停和高吞吐日志下的 CPU、内存、响应延迟、丢行及孤儿进程。补测 ACC-INST-04 WebSocket 日志与事件流 |
| 3 容器 | LIM-01/18。Windows 上 Docker 引擎管道不可用，未找到 Podman | 两种引擎分别跑实例与 container Unit，核实绝对工作目录、标准输入、日志、优雅停止、超时清理与重建。记录容器残留和名称冲突 |
| 4 Agent、运维 | LIM-02/04。ACC-CONT-02 热接管、Linux 双进程、aarch64 实机和远程接管仍待验证 | 断网、重启 Agent、重连 Runtime，核对命令重放、状态收敛、离线回收及进程归属。分平台记录 |
| 5 Windows、QA | 网络、安装、真实核心（LIM-03/21）。[磁盘预检](../crates/cocktail-control/src/instance/registry.rs#L3096)仍调用 df，缺命令时返回空值 | 验证监听地址、端口冲突、断网重试和磁盘不足提示。联网安装后校验真实 JRE，启动并停止 MC，验证插件来源、备份恢复与卸载 |
| 6 QA | ACC-SCHED-02、DATA-04、NET-01/02、COMM-02 等专项 | 在一次性世界、隔离网络和低权限账号下验证自动化授权、世界重置确认、防火墙权限及教程进度。Linux 权限矩阵已由 CI 补验 |

若出现数据丢失、越权、无法停机或恢复失败，建议暂停受影响路径并留存复现记录。进入 BT 前逐项复核，注明平台、构建、失败与跳过原因及维护者处置。其余 LIM-05–08、10–14、16–17、19 沿用原计划范围，MSI 仍为可选验证项。
