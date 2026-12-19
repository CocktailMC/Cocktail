# Windows AT-D 验收报告

后续阶段见 [AT.03 → BT-D 准入评估](btd-entry.md)，含同提交 CI 复核及延期项处置。

## 2026-12-19 AT-D 退出复验与 AT 准入

**本地已执行范围 PASS。** 维护者书面批准按现有范围推进 AT，授权在候选提交通过检查后手动发布 `26Q4.08.AT.01`。以同一提交上的 GitHub Actions 检查、E2E 和人工发布结果为最终依据。下文的旧失败记录保留作对照。

| 条件 | 结果与依据 |
|---|---|
| EXIT-01、05 | [AT-D 最终矩阵](acceptance-evidence/atd-exit.json) 33 通过、0 失败、24 跳过，277/277 断言通过。下表列出跳过项的补验与去向。 |
| EXIT-02 | 本轮已测范围没有已知未处置 P0/P1。针对旧库新增空表升级、重复启动、非空缺配置时保留数据的回归测试。其余限制按下表和验收计划 §15 跟踪。 |
| EXIT-03 | AT-D 的 health、版本文件与管理端 About 均为 26Q4.08.AT-D.01，release 为 26Q4。使用 Vite 加载 AboutPage 并用 React 渲染核对。版本解析与排序单测通过。 |
| EXIT-04、06 | Windows 控制面测试 215 通过、3 个外部库用例单独补验。发布脚本 28/28、安装器 18/18。Linux 本机与 aarch64 未验证。CI 依据为候选提交对应的 DT release 和 E2E verify，容器健康检查改用双引号，版本标签指向构建提交。 |
| EXIT-07 | Windows 本机从 E2E 的旧表 SQL 启动成功。使用 DT.01（26Q4.07）基础表、面板名和停用计划任务升级，清空及删除兼容快照后两次重启均保留数据。离线还原升级前副本后核对面板名、任务、旧表及 SQLite integrity_check，均通过。未用旧二进制运行完整生产副本。 |
| EXIT-08、09 | [AT 发布说明](releases/26Q4.08.AT.01.md) 已通过手动 plan 试算。未实测能力和回滚步骤随包披露。 |
| EXIT-10、11 | 维护者于 2026-12-19 追认数据库与安装器例外，接受隔离升级与回滚验证范围。见[冻结记录](feature-freeze.md)。仅在自动门禁通过后执行手动 AT 发布。 |

### 脚本跳过项与后续责任

| 用例 | 处置 |
|---|---|
| ACC-ENV-02、ACC-ID-04、ACC-DOCS-01/03/04 | 由构建、版本单测、文档复核及发布脚本覆盖，原始脚本状态仍为 SKIP。 |
| ACC-INSTALL-01..05、ACC-CONT-02、ACC-LINUX-01/02 | 运维在 AT 期间验证联网安装、Windows 包、MSI、真实部署回滚、Linux 双进程与 aarch64。此前使用隔离副本并保留离线备份。 |
| ACC-INST-04、ACC-JRE-01、ACC-DOCKER-01、ACC-PLUG-01/02 | QA 在 AT 期间验证真实核心与 JRE、容器及插件来源，限制在测试实例。 |
| ACC-SCHED-02、ACC-DATA-04、ACC-NET-01/02、ACC-COMM-02、ACC-RBAC-03 | QA 在 AT 期间以最小权限账号、一次性世界和隔离网络补测，避免在生产环境执行破坏性操作。 |
| 其他限制 | 数据库维护者在 AT 期间验证 MySQL 物理切换。运行时维护者复核高吞吐日志和远程接管。所有延期项在 BT-D 前评审。 |

## 2026-12-19 较早的复验结论（历史）

**保留 AT-D，暂缓 AT。** 本轮使用 `83d2589` 加本地未提交改动，重新构建 Windows control、init 和管理端。版本仍为 `26Q4.08.AT-D.01`。下方 12 月 18 日的记录仅代表当时的基线。

- Windows 脚本 `20261219-102448-f6ccfc` 共 33 项通过、0 项失败、24 项跳过，277/277 个断言通过。详见[逐项结果、跳过原因和文件摘要](acceptance-evidence/windows-20261219.json)。本地原始日志位于 `.tmp-acceptance/round-1219/`。
- 首次使用系统临时目录时遇到 Windows 拒绝访问。改用工作区临时目录后，首轮完整运行通过 275/277 个断言。修订脚本后，启动与重启最多等待 5 秒确认端口监听，判定与记录共用同一次观测。运行中恢复仍须 HTTP 400 且明确提示先停机，兼容新旧两条错误消息。两次使用相同产品二进制。
- Rust 四包通过 `cargo test --no-run --message-format=json` 枚举测试程序，再分别从空的可写目录运行，285 项通过、3 项忽略。直接运行时默认临时目录或相对数据目录有权限错误，强制设置 `COCKTAIL_DATA_DIR` 又会改变默认路径断言。最终保留默认相对路径，仅将 TEMP、TMP 指向工作区。忽略项为 PostgreSQL、MySQL 集成和 PostgreSQL 物理主备切换。
- Rust fmt 通过，Clippy 通过并有警告。管理端 lint 和生产构建通过。安装器单测 18/18、发布脚本单测 28/28 通过。本轮常规检查未执行真实联网安装或本地 Linux 验收。三个数据库用例另行补验如下。

### 2026-12-19 PostgreSQL 19.0 补验

Windows 使用本机 PostgreSQL 19.0 程序，分别在随机回环端口创建临时主库和物理备库，业务连接使用普通数据库所有者。未使用现有 5432 实例。两项显式运行的 Rust 测试均通过，见[测试摘要](acceptance-evidence/postgres19-20261219.txt)。

- `db_config::tests::postgres_integration` 通过。覆盖建表、登录会话、业务读写、事务回滚、审计及拒绝无关集群。
- `db_config::tests::postgres_physical_failover` 通过。确认只读备库收到会话后停止主库，提升备库，验证连接池切换、原会话有效、新写入成功，按持久化配置重建连接池后仍能读回数据。
- 两次直接调用 `pg_ctl stop` 均被 Windows 拒绝。最终由创建临时集群的外层脚本按测试请求执行相同的停机和提升命令，并返回真实退出码。未改动 Rust 断言。此结果仅覆盖外部提升后的应用切换，不代表数据库自行选主、跨机容灾或零数据丢失。CI 的 PostgreSQL 16 和 MySQL 容器任务仍待复验。

### 2026-12-19 MySQL 8.4 补验

Windows x64 使用官方便携包 8.4.13.1（服务器返回 8.4.13），仅绑定随机回环端口。首轮管理连接因 `root@localhost` 不匹配 `127.0.0.1` 被拒，未进入业务测试。第二轮单独创建回环管理账号，应用账号仅获 `cocktail` 测试库权限。

`db_config::tests::mysql_integration` 通过，耗时 8.08 秒，测试后库内有 22 张表，见[测试摘要](acceptance-evidence/mysql84-20261219.txt)。覆盖建表、登录会话、业务读写、事务回滚、审计和集群标识校验。主端不可达时使用同一实例模拟可写备端，未验证 MySQL 真实主备复制和提升。未注册服务，未使用已安装的 MySQL 8.0。

### 升级与准入阻塞

1. [E2E verify](https://github.com/CocktailMC/Cocktail/actions/runs/50301934921) 结果为 128 通过、1 失败。Windows 复用 `scripts/e2e_verify.sh` 的旧库 SQL，确认缺少 `instances.payload` 时启动退出，错误为 `no such column: payload`。需明确这种旧表的兼容范围并复验，不能直接删除失败断言。
2. 对照组使用 `v26Q4.07.DT.01` 的 `db.rs` 基础建表 SQL（包含 `payload`），设置自定义面板名和一条停用的旧计划任务。启动后面板名保留，任务写入 `control_state`。先清空快照中的任务，再删除快照，两次重启均保留任务、启用状态和下次运行时间。仅覆盖合成数据，完整旧部署升级和回滚仍待验证。当前实现以数据库为准，旧版 SQLite 首次导入仍需备份 `state.json`。
3. [DT release 检查](https://github.com/CocktailMC/Cocktail/actions/runs/50301934973) 中，已提交版本的 Rust、Windows、WASM、管理端通过。数据库容器初始化时 Docker 将 PostgreSQL 健康检查的 `-U` 解析为自身选项，退出码 125，未执行数据库测试。需修正服务参数引用并重跑。该 CI 不覆盖未提交改动。
4. 晋级前仍需在候选提交上通过检查，补登记数据库及安装器冻结例外，统一计划任务存储说明，处理未验证项并取得维护者书面批准。详见[准入标准](acceptance.md#14-at-d--at-的退出标准)。

## 2026-12-18 历史记录

> 状态：**最终结果**（2026-12-18 最终复跑完成；取代 2026-12-18 00:03 的 DRAFT 占位）
> 验收日期：2026-12-17 晚 – 2026-12-18 上午（Asia/Shanghai）；最终复跑：2026-12-18 10:20 +08:00
> 目标版本：`26Q4.08.AT-D.01`（工作树 semver `26.4.8-AT-D-01`）；上一公开版本：`v26Q4.07.DT.01`
> 验收计划：[acceptance.md](./acceptance.md)；冻结范围：[feature-freeze.md](./feature-freeze.md)
> 发布说明：[releases/26Q4.08.AT-D.01.md](./releases/26Q4.08.AT-D.01.md)
> 验收基线：`main` @ `86626d9` + 本 AT-D 改动（验收代码提交 `039b9de`，已推送）；被测二进制与静态资源由该工作树构建。本轮不创建 tag / GitHub Release
> CI：`DT release` run [50211366134](https://github.com/CocktailMC/Cocktail/actions/runs/50211366134)（checks 全绿，自动规划未发布）与 `E2E verify` run [50211366075](https://github.com/CocktailMC/Cocktail/actions/runs/50211366075) 在 `039b9de` 上均 success（2026-12-18 02:44 UTC）

## 1. 结论

**Windows 本机 AT-D 开发者验收（已执行范围）：PASS。**

| 指标 | 结果 |
|:---|:---|
| 验收 case | **33 PASS / 0 FAIL / 24 SKIP**（共 57） |
| 断言 / 检查项 | **277 / 277 passed，0 failed** |
| 最终脚本结论 | `verdict: PASS`；`run_id: 20261218-102020-771731` |
| 已执行范围内的未关闭 P0 / P1 | **0** |
| 首轮复跑（2026-12-17 23:31，`run2`） | 24 PASS / 9 FAIL / 24 SKIP；其中 5 项为脚本自身问题，4 项为产品缺陷；全部产品缺陷已修复并在本轮复验 |

**结论边界**：

- 这是 **Windows 上已执行范围**的验收结论，不等于全部 57 个 case 都已运行；24 个 SKIP 项及原因见 §5，不能写成“已验证”。
- 它不构成 **AT-D → AT** 的晋级批准（见 [acceptance.md](./acceptance.md) §14）；安装 / 升级 / Linux / Docker 等验证缺口仍需在后续阶段关闭。
- 它也不表示版本已发布：`v26Q4.08.AT-D.01` 的 commit / tag / GitHub Release 仍由维护者创建（CI 不自动把 DT 晋级到 AT-D）。

## 2. 环境与基线

| 项 | 值 |
|:---|:---|
| 主机 / 系统 | Windows 10（10.0.19045），x86_64 |
| 工具链 | rustc 1.99.1、cargo 1.99.1、Node v24.16.0、Python 3.12.14（随会话提供的 bundled Python） |
| 运行时形态 | Windows embedded（control + `cocktail-init` 子进程）；detached 禁用 |
| 容器 | Docker 可执行文件存在但 daemon 不可用（`//./pipe/docker_engine` 不存在）；Podman 不在 PATH |
| Linux | 无 Linux 主机；本轮未执行 Linux 本地验收 |
| 被测二进制 | `.tmp-check-target/debug/cocktail-control.exe`（2026-12-18 10:14 构建，含最终修复）与同目录 `cocktail-init.exe` |
| 管理端静态资源 | 用当前源码构建到 `.tmp-acceptance/admin-dist`，通过 `COCKTAIL_WEB_ROOT` 提供；未写 `admin/dist`（沙箱限制） |
| 数据目录 / 端口 | 验收脚本每次使用独立临时工作目录、临时 `data/` 与随机 loopback 端口；未触碰仓库真实 `data/` |

### 2.1 基线检查（ACC-ENV-02 / ACC-ID-04）

| 检查 | 结果 |
|:---|:---|
| `cargo fmt --all -- --check` | 通过（2026-12-18 复检，无 diff） |
| `cargo test -p cocktail-control --lib` | **182 passed / 0 failed**（见下方沙箱说明） |
| `cargo test -p cocktail-init -p cocktail-shared -p cocktail-unit` | cocktail-init **24** lib tests + **2** integration tests、cocktail-shared **12**、cocktail-unit **29**，全部通过；合计 **249 passed / 0 failed**（含 control 的 182） |
| `python scripts/release/test_cocktail_release.py` | **28 tests OK**（含 AT-D manual plan、set-version、notes 校验） |
| 发布 fixture 试算 | `--mode manual --stage AT-D --bump major --minor 01 --build-id 1842` → `26Q4.08.AT-D.01` / tag `v26Q4.08.AT-D.01` / notes source `docs/releases/26Q4.08.AT-D.01.md` |
| `cargo clippy -p cocktail-control -p cocktail-init -p cocktail-shared -p cocktail-unit --all-targets` | **0 errors**；仍有 warnings（仓库规则 `clippy_deny_warnings=false`，不作为门禁失败） |
| 管理端 | `oxlint`：0 errors / 67 warnings；`tsc -p tsconfig.app.json --noEmit`：exit 0；构建产物通过 `ACC-ID-02` / `ACC-ID-03`（版本 26.4.8-AT-D-01，无旧 26.4.11 字符串） |
| WASM 插件构建 | 本机未重复执行；CI `WASM plugins` job 在 `039b9de` 上通过（run 50211366134） |
| Windows zip / MSI / Linux 包 / 升级回滚 / 迁移 | 本轮未执行（SKIP，见 §5）；Windows zip 由 CI `windows-smoke` 门禁覆盖（本次 main 推送未触发该 workflow） |
| GitHub Actions CI | **已通过**：`DT release` run 50211366134 全绿（Rust fmt / clippy / 四包测试、WASM 插件、admin lint+build、Windows tests；自动规划未发布）；`E2E verify` run 50211366075 success；两者均在 `039b9de` 上（2026-12-18 02:44 UTC） |

**沙箱对 `cargo test` 的影响（必须区分环境与代码）**：本会话的 Windows 沙箱不允许 shell 向 `crates/`、`data/` 等目录写入。直接在本仓库执行 `cargo test -p cocktail-control --lib` 时，7 个测试因为 `data/instances` 无法创建而失败（`os error 5`，`拒绝访问`），不是断言失败；同一份当前源码构建出的 test exe 从可写工作目录（`.tmp-testcwd/`）运行得到 **182 passed / 0 failed**。GitHub Actions runner（Linux / Windows）的工作区可写，按 `checks.yml` 正常执行即可；本轮不把沙箱 ACL 失败计为产品失败。`hardening` 的“不可解析主机”测试已改为使用非法 DNS 标签，避免依赖本地 DNS 对 `.invalid` 的解析行为。

## 3. 验收执行方式

```powershell
# bundled Python，最终复跑
python scripts/acceptance_atd.py `
  --control  D:\Cocktail\.tmp-check-target\debug\cocktail-control.exe `
  --init     D:\Cocktail\.tmp-check-target\debug\cocktail-init.exe `
  --web-root D:\Cocktail\.tmp-acceptance\admin-dist `
  --artifact-dir D:\Cocktail\.tmp-acceptance\final
```

- 脚本为 Python 标准库实现（Windows 优先），不访问外网；每个 run 使用独立临时 `data/`、随机 loopback 端口，结束后清理工作目录。
- 最终 run 的完整断言、请求/响应证据与日志保存在 [acceptance-evidence/windows-results.json](./acceptance-evidence/windows-results.json) 与 [acceptance-evidence/windows-console.log](./acceptance-evidence/windows-console.log)；本地原始 artifact 在 `.tmp-acceptance/final/`。
- 首轮（`run2`）产物保留在 `.tmp-acceptance/run2/`（未随仓库提交），用于对照“发现 → 修复 → 复验”。

## 4. 已执行 case 结果（33 PASS，277/277 checks）

| Case | 结果 | 检查数 |
|:---|:---|:---|
| ACC-ENV-01 验收基线 / 版本源 | PASS | 7/7 |
| ACC-ENV-03 版本源一致 | PASS | 7/7 |
| ACC-ID-01 `/health` 身份（`26Q4.08.AT-D.01` / `26Q4` / `ok`） | PASS | 9/9 |
| ACC-ID-02 管理端静态站点 + 安全响应头 + SPA fallback | PASS | 19/19 |
| ACC-ID-03 管理端版本产物（新 semver，无旧 DP） | PASS | 3/3 |
| ACC-AUTH-01 首次 setup | PASS | 8/8 |
| ACC-AUTH-02 登录 / Cookie / `/auth/me` / 登录限流 | PASS | 12/12 |
| ACC-AUTH-03 CSRF 校验 | PASS | 4/4 |
| ACC-AUTH-04 鉴权门 / 登出 | PASS | 8/8 |
| ACC-AUTH-05 2FA setup/verify/disable + 已启用重绑拒绝 | PASS | 15/15 |
| ACC-AUTH-06 `COCKTAIL_API_TOKEN` owner 级 + CSRF 豁免 | PASS | 6/6 |
| ACC-RBAC-01 角色权限与负向权限（含 bulk delete 仅 admin/superadmin） | PASS | 20/20 |
| ACC-RBAC-02 插件 Token 路径白名单 | PASS | 9/9 |
| ACC-INST-01 实例 CRUD + 删除保留数据/备份/计划任务 | PASS | 13/13 |
| ACC-INST-02 启停 / 重启 / 状态收敛（含同进程真实监听） | PASS | 10/10 |
| ACC-INST-03 端口账本 / 启动失败回滚 / 缺失 jar 失败 | PASS | 9/9 |
| ACC-INST-05 预检 / EULA / clone / spec / 版本比对（脚本范围） | PASS | 8/8 |
| ACC-DATA-01 世界导出与备份隔离 / 下载 | PASS | 8/8 |
| ACC-DATA-02 备份 CRUD / 预览 / 删除 / 快速连续备份 ID 唯一 | PASS | 11/11 |
| ACC-DATA-03 恢复安全不变量（停止态、恢复前快照、原子替换） | PASS | 11/11 |
| ACC-DATA-05 文件管理 + 路径穿越拒绝 | PASS | 9/9 |
| ACC-SCHED-01 计划任务 CRUD + 持久化 | PASS | 4/4 |
| ACC-UNIT-01 Windows `process` Unit 生命周期 + 日志 | PASS | 14/14 |
| ACC-UNIT-03 端口预检 / readiness / 失败原因 | PASS | 7/7 |
| ACC-UNIT-04 Unit 投影边界 / 模板 / Driver | PASS | 5/5 |
| ACC-UNIT-05 Unit 停止 / 删除失败语义（无容器引擎负路径） | PASS | 5/5 |
| ACC-JOB-01 Job 状态机 / 列表 / 取消 / deadline 语义 | PASS | 7/7 |
| ACC-CONT-01 控制面重启持久化 | PASS | 13/13 |
| ACC-CONT-03 Windows embedded 运行时 | PASS | 2/2 |
| ACC-CONT-04 数据存储布局 / 迁移说明 | PASS | 3/3 |
| ACC-UPD-01 更新检查端点 + AT-D 版本解析 | PASS | 3/3 |
| ACC-COMM-01 社区 API 子集（封禁 / 排行榜 / 档案） | PASS | 6/6 |
| ACC-DOCKER-02 容器引擎不可用时的负路径 | PASS | 2/2 |

## 5. SKIP 项（24，未作为“通过”）

| Case | 原因 |
|:---|:---|
| ACC-DOCKER-01 | 无可用 Docker / Podman daemon；容器实例 / container Unit 端到端未验证（延期 BT-D） |
| ACC-SCHED-02 | 自动化规则未由脚本执行；只有单元测试覆盖 |
| ACC-INST-04 | WebSocket 日志 / 事件流未由 stdlib 脚本执行；REST `/logs` 在 ACC-INST-02 覆盖 |
| ACC-DATA-04 | 世界重置的管理端确认需手工 / UI 复核；后端仅覆盖运行态负路径（ACC-DATA-03） |
| ACC-INSTALL-01 | Windows zip 打包未在本机执行；CI `windows-smoke` 是打包门禁（未在本地运行） |
| ACC-INSTALL-02 | Linux 打包 / install smoke 无法在 Windows 执行 |
| ACC-INSTALL-03 | 升级 / 回滚 runbook 未执行 |
| ACC-INSTALL-04 | 整体 `data/` 迁移未执行 |
| ACC-INSTALL-05 | MSI 为可选产物，未验证 |
| ACC-JRE-01 | 未做真实 JRE 下载 / `java -version` 校验 |
| ACC-PLUG-01 | 内容仓库安装需要外网，未验证 |
| ACC-PLUG-02 | WASM 插件构建属于基线检查（`scripts/build-wasm-plugins.ps1`），未由本脚本执行 |
| ACC-NET-01 | netops / fleet 管理员操作需要管理员权限，未执行 |
| ACC-NET-02 | 防火墙 / 权限前提为静态 / 文档检查 |
| ACC-COMM-02 | 视频教程进度为已知内存态缺陷，未执行 |
| ACC-LINUX-01 | 无 Linux 主机；CI 结果未在本地执行 |
| ACC-LINUX-02 | Linux detached / systemd / e2e / install-smoke 无法在 Windows 运行 |
| ACC-RBAC-03 | `rbac_matrix.sh` 为 Linux bash 脚本，未在 Windows 运行 |
| ACC-DOCS-01 | 文档链接 / 版本一致性由文档 owner / Lead 单独复核（见 §7） |
| ACC-DOCS-03 | 发布说明结构由 `scripts/release` 单测与 fixture 校验（28 tests OK） |
| ACC-DOCS-04 | “不夸大”审查为文档复核，不是运行时检查 |
| ACC-ENV-02 | 基线 fmt / clippy / 测试 / WASM / admin 构建单独执行；结果见 §2.1（WASM 仍缺） |
| ACC-ID-04 | `release_check` 解析 / 排序由 cargo 单测覆盖（已通过） |
| ACC-CONT-02 | 运行中实例 / Unit 的热接管需要 abrupt control-only kill，默认脚本路径未执行 |

## 6. 验收期间发现并处置的缺陷

> 首轮 `run2` 的失败项 + 审计发现的同范围问题均在最终复跑前关闭；下表的“复验”列只引用实际通过的 case / 单测。**未发现未关闭的 P0；已执行范围内未关闭的 P1 为 0。** 更完整的已知限制见 [acceptance.md](./acceptance.md) §15 与发布说明 `Known issues`。

| ID | 级别 | 发现 | 处置 / 复验 |
|:---|:---|:---|:---|
| ATD-D01 | P1 | 实例 `start` / `restart` 后长期停在 `starting`（进程已监听、PID 存活，状态 9–25s 后才变） | `start_instance` 在 spawn 后不再推进 `updated_at`，让 init 的 `Running` 事件生效；回归测试 `status_event_applies`。复验：ACC-INST-02、ACC-DATA-03 PASS |
| ATD-D02 | P1 | 备份 ID 路径穿越：`%2E%2E` 等可让删除 / 恢复 / 预览越出 `data/backups/<id>/`，`DELETE` 可清空全部备份或删除任意相对路径 | control `validate_backup_id` + init `backup_path` 双层校验；新增单测；正常备份路径 ACC-DATA-02 / 03 PASS |
| ATD-D03 | P1 | 世界导入在验证 / 解压前删除旧世界；损坏 zip 可造成世界丢失 | 先解压到 staging，再原子换入并保留旧目录回滚；`world_upload` 也使用 staging 解压；新增单测；ACC-DATA-01 / 03 PASS |
| ATD-D04 | P1 | Windows 下世界名如 `C:foo` 可绕过 `../` 校验，`Path::join` 逃离实例目录（reset / export / import） | 世界名必须是单个普通路径段并拒绝保留设备名；新增单测；ACC-DATA-01 / 03 PASS |
| ATD-D05 | P2 | `POST /worlds/{world}/export` 仍写入 `data/backups/`，且返回 id 与磁盘文件名不一致 | 导出改为 `data/exports/<instance>/<world>-<stamp>-<rand>.zip`，唯一名、24h 清理、id 即文件名；ACC-DATA-01 PASS |
| ATD-D06 | P1 | 同秒备份 ID 冲突，恢复前快照可能覆盖正在恢复的备份 | 备份 ID 改为时间戳（毫秒）+ 随机后缀；快照使用独立 ID；快速连续备份探针通过（ACC-DATA-02） |
| ATD-D07 | P1 | 2FA 已启用时，被劫持会话可静默重新 `setup` 用自己的 TOTP 换绑 | 已启用时 `POST /auth/2fa/setup` 返回 400；重绑必须先验证密码 + 当前 TOTP 关闭；新增回归测试；ACC-AUTH-05 PASS |
| ATD-D08 | P1 | `POST /fleet/bulk` 的 `action=delete` 只按 `stop` 权限放行，`support` / `developer` 可绕过单实例删除权限 | handler 内对 delete 额外要求 `settings`；新增回归测试；ACC-RBAC-01 PASS（support 403，admin 200） |
| ATD-D09 | P2 | 管理端 `/` 与静态资源缺少 CSP / `X-Frame-Options` / `nosniff`（安全头层在 fallback 之前） | CORS / 安全头 / Trace 层移到 fallback 之后；CSP 显式放行既有 Font Awesome CDN、YouTube / Bilibili iframe 与外部媒体；ACC-ID-02 PASS |
| ATD-D10 | P2 | Unit 端口预检 / readiness 失败的根因被刷新逻辑覆盖成 "process is no longer running" | `preserved_failure_detail` 保留失败态 `last_error`；ACC-UNIT-03 PASS |
| ATD-D11 | P2 | Unit 崩溃循环中每次“启动成功”都清零 attempts，指数退避 / 5 次上限实际不生效 | 仅在连续稳定 active 60s 后清零；新增崩溃循环测试；ACC-UNIT-03 / 05 PASS |
| ATD-D12 | P2 | 控制面重启时若实例处在过渡态，Job 永久停在 `unknown` | reconcile 周期调用 `converge_unknown` 补收敛；新增单测；ACC-JOB-01 PASS |
| ATD-D13 | P2 | 版本 / 流水线：semver 丢失 minor；`AT-D` / `BT-D` / `RC-D` tag 解析成 `AT` / `BT` / `RC`；health / About 显示旧格式；人工阶段发布说明不完整 | `to_semver` 保留 stage + minor；`CocktailVersion` 支持 minor、零填充与 semver 映射；health / About 显示 `26Q4.08.AT-D.01`；非 DT 阶段强制 `docs/releases/<version>.md`；Python 28 tests + cargo 单测 + ACC-ENV-03 / ID-01 / ID-03 / UPD-01 PASS |
| ATD-D14 | P2 | 计划任务自动停用时文案错误、`next_run_at` 被推到 1 小时后 | 文案改为“已自动停用，需删除重建”，`next_run_at` 不再假推进；ACC-SCHED-01 PASS；计划任务仅存 `state.json` 的限制见下 |
| ATD-D15 | P2 | 迟到的 `Starting` 事件可能覆盖 spawn 失败后的 `Crashed` 回滚 | `status_event_applies` 以事件时间与状态机双重约束；新增回归测试；ACC-INST-02 / 03 PASS |
| ATD-D16 | P2 | 管理端删除实例确认文案声称会删除工作目录 / 备份 / 任务，与后端“只删记录并停进程”不符 | 单删 / 批量删除文案改为准确描述；ACC-INST-01 的保留语义断言 PASS（文案为静态复核） |
| ATD-D17 | P2 | `state.json` 非原子写，截断会丢计划任务 | `persist()` 改为 tmp + rename 原子替换；计划任务仍只存 `state.json`（无 SQLite 表），作为已知限制保留 |

## 7. 文档与发布材料复核

- `README.md`、`docs/README.md`、`docs/feature-freeze.md`、`docs/acceptance.md`、`docs/development.md`、`docs/operations.md`、`docs/security.md`、`docs/units.md`、`docs/api.md`、`docs/architecture.md` 与发布说明统一到 AT-D / `26Q4.08.AT-D.01`；未发布状态、冻结范围与平台限制在文中明示。
- 相对链接与版本一致性复核通过（`docs/acceptance-evidence/` 与本报告已就位）；`26.4.11-DP` 仅仍出现在 `.review` 历史评审、历史 RFC 与测试中作为旧格式解析样例，以及未纳入本轮的 `design/visual-language/` 设计稿中；不作为当前产品事实。
- 发布说明 `docs/releases/26Q4.08.AT-D.01.md` 通过 `scripts/release` 结构校验（H1 + `## Changes` / `## Known issues` / `## Upgrade notes`），并记录 AT-D 入口批准与“尚未发布”。
- 本报告写入后已同步更新 `docs/acceptance.md` 顶部状态与 release notes 的验收日期口径。

## 8. 仍存在的验证缺口与已接受限制

**本轮未验证（不得表述为通过）**

- Docker / Podman 容器路径（实例 console / player / stop、container Unit、workdir、日志采集、podman 兼容）。
- Linux 本地实机验收（未执行）；aarch64；systemd 双服务。Linux CI 单测 / E2E 已在 `039b9de` 上通过（见 §2.1），但不能替代本地实机验收。
- Windows zip / MSI 安装、Linux deb / rpm 安装、升级 / 回滚、整目录迁移、跨版本 SQLite schema 迁移。
- 真实 JRE 下载与 `java -version` 校验；真实 Minecraft 服务端启动 / 停止 / 装核。
- 内容仓库安装、WASM 插件构建、.NET 插件宿主、netops 管理员操作、浏览器 UI 逐页交互、WebSocket UI 重连、运行中实例 / Unit 的 abrupt-kill 热接管、自动化规则实际触发。

**已知限制（已接受，详见 feature-freeze / acceptance §15 与发布说明）**

- 计划任务只存于 `data/state.json`（已原子写，但无 SQLite 表；缺失 / 损坏会丢任务）。
- 多节点半成品、无 HA、SQLite 单文件；`units` 仍是实例只读投影；无 Unit 创建 / 编辑表单。
- 上传 / 下载全量内存缓冲；世界重置 API 无服务端确认；`server.properties` 重写丢注释；实例 `auto_restart` 固定 2s 无退避与上限；教程进度内存态；默认 `0.0.0.0:11011` 明文等安全边界。
- CSP 放行了既有 CDN 资源（Font Awesome）与视频 iframe；本轮未做浏览器渲染回归，图标 / 视频实际显示未在 UI 中验证。

## 9. 结论与后续动作

1. **AT-D 开发者验收（Windows 已执行范围）通过**：33 PASS / 0 FAIL / 24 SKIP，277/277 checks；首轮发现的产品缺陷已全部关闭并复验。建议记录为 `26Q4.08.AT-D.01` 的入口验收结果。
2. **发布前**：维护者需将当前工作树提交到 `main`，在发布提交上跑通 CI `checks`（含 WASM、admin、Windows / Linux 测试），再在 Actions 手动运行 `DT release`：`confirm=release`、`stage=AT-D`、`bump=major`、`minor=01`。tag / Release 目前尚未创建，本报告不构成已发布声明。
3. **AT-D → AT 未批准**：需关闭 / 由维护者书面接受 §8 的缺口（尤其安装升级、Linux CI、Docker / Podman 与真实 MC 路径），并满足 [acceptance.md](./acceptance.md) §14 的 EXIT 条件。24 个 SKIP 项在晋级前须逐项给出“补验 / 接受 / 延期”。
4. **提交、CI 与发布状态**：验收在 `86626d9` 基线的 AT-D 工作树上完成，验收代码已作为 `039b9de`（`release: freeze scope and enter AT-D (26Q4.08.AT-D.01)`）推送到 `main`；`DT release` run 50211366134（checks 全绿，自动规划判定不发布）与 `E2E verify` run 50211366075 均 success。本轮**未创建 tag / GitHub Release**，AT-D 发布仍由维护者在 Actions 手动执行 `DT release`（`confirm=release`、`stage=AT-D`、`bump=major`、`minor=01`）。验收证据文件与报告随 `039b9de` 落库；本文的 CI 记录随后以 docs 提交补充。

## 10. 证据文件

- [acceptance-evidence/windows-results.json](./acceptance-evidence/windows-results.json)：最终 run 的全部 case、断言、环境与摘要。
- [acceptance-evidence/windows-console.log](./acceptance-evidence/windows-console.log)：最终 run 的控制台输出。
- 本地原始 artifact：`.tmp-acceptance/final/`（含 `server-1.log`、`server-2.log`、`world-download.zip`）。
- 可复跑脚本：[scripts/acceptance_atd.py](../scripts/acceptance_atd.py)；命令见 §3。
