# 开发指南

从仓库根目录运行命令。首次构建请先按[签名与部署](signing.md)配置测试密钥。全套测试执行 `node scripts/test-signed.mjs`，脚本会生成独立的测试密钥。

## 提交前检查

```bash
cargo fmt --all -- --check
cargo check --locked --workspace --all-targets
cargo test --locked -p cocktail-control -p cocktail-init -p cocktail-shared -p cocktail-unit --lib
npm --prefix admin ci
npm --prefix admin run lint
npm --prefix admin run build
python3 scripts/test_install.py
```

Windows 可用 `py -3 scripts/test_install.py`。普通 Rust 测试跳过真实数据库用例。使用可丢弃的专用空库运行以下测试，它们会创建表、管理员和业务数据。分别通过环境变量 `COCKTAIL_TEST_POSTGRES_URL` 和 `COCKTAIL_TEST_MYSQL_URL` 提供连接串。服务版本与准备步骤见 [CI 配置](../.github/workflows/checks.yml)。

```bash
cargo test --locked -p cocktail-control --lib db_config::tests::postgres_integration -- --ignored --exact
cargo test --locked -p cocktail-control --lib db_config::tests::mysql_integration -- --ignored --exact
```

物理主备测试 `postgres_physical_failover` 会停止主库并晋升备库，需另建隔离集群。测试所需的目录、连接串和 `pg_ctl` 路径见[测试实现](../crates/cocktail-control/src/db_config.rs)。

## 工具链

| 工具 | 版本/要求 | 说明 |
|:---|:---|:---|
| Rust | stable 通道；workspace `edition = "2024"` | CI 使用 `dtolnay/rust-toolchain@stable`，并安装 `rustfmt`、`clippy`；仓库未提供 `rust-toolchain.toml`，未声明最低版本（未验证） |
| Node.js | 22 | CI（`checks.yml`、`install-smoke.yml`、`e2e-verify.yml`、`windows-smoke.yml`）统一 `node-version: "22"`；`admin/package.json` 无 `engines` 字段，不会强制版本 |
| Python | 3.11+ | `scripts/package_linux.py` 的文档字符串要求 Python 3.11+（依赖 `tomllib`）；CI 使用 3.12 |
| nfpm | 2.41.3 | Linux 打包脚本内置版本号，缺失时自动下载到 `dist/tools/` |
| WiX Toolset | v3（`candle`/`light`/`heat`） | 仅 Windows MSI 需要；未安装时 zip 仍会生成。另有基于 WiX v7 的 `scripts/package-windows-msi.ps1`，未被 CI 调用、未验证 |
| bash | — | e2e、RBAC、Linux 打包相关脚本使用 bash；Windows 上需 WSL/Git Bash |
| PowerShell | — | Windows 打包与压测脚本 |

## 本地构建与运行

```powershell
# 终端一
$env:COCKTAIL_BIND = '127.0.0.1:11011'
./scripts/package-windows.ps1
$env:COCKTAIL_WEB_ROOT = (Resolve-Path dist/stage-win/web).Path
./dist/stage-win/cocktail-control.exe

# 管理端开发服务器（另开终端）
cd admin
npm ci
npm run dev
```

生产式构建：

```bash
cargo build --release -p cocktail-control -p cocktail-init --bins
cargo build --target wasm32-unknown-unknown \
  -p cocktail-plugin-watchdog -p cocktail-plugin-speclint \
  -p cocktail-plugin-gameops -p cocktail-plugin-esplus
cd admin && npm ci && npm run build
```

- `cocktail-init` 同时提供 `cocktail-init`（JSON-RPC 工作进程）与 `cocktail-runtime`（detached manager）两个可执行目标。
- `cocktail-agent` 的 bin 目标声明在 `crates/cocktail-control/Cargo.toml`。
- WASM 插件也可用 `scripts/build-wasm-plugins.ps1` 构建。
- 辅助脚本：`scripts/run-control.cmd`（`cargo run -p cocktail-control`）、`scripts/run-admin.cmd`（`cd admin && npm run dev`）、`scripts/build-linux.sh`（WSL 辅助脚本：同步源码到 `~/cocktail-linux-build`，在 Linux 侧构建；未实测）。
- 本地数据默认写在 `data/`，可用 `COCKTAIL_DATA_DIR` 改根目录；调试时建议 `COCKTAIL_BIND=127.0.0.1:11011`。

## 测试

| 类型 | 命令/位置 | 说明与状态 |
|:---|:---|:---|
| Rust 单测 | `cargo test -p cocktail-control -p cocktail-init -p cocktail-shared -p cocktail-unit` | CI 在 `ubuntu-latest` 与 `windows-latest` 各跑一次；AT-D 的 Windows 复跑结果与测试数量以 [acceptance-report.md](./acceptance-report.md) 为准，本文件不写死数量 |
| E2E | `bash scripts/e2e_verify.sh` | 需要先构建 `target/release/cocktail-control`、`target/release/cocktail-init` 与 `admin/dist`；脚本设置 `COCKTAIL_BIND=127.0.0.1:11011`、`COCKTAIL_WEB_ROOT=admin/dist`；工作目录 `target/e2e-run`，日志 `/tmp/e2e`；失败以非 0 退出。未实测 |
| RBAC 矩阵 | `bash scripts/rbac_matrix.sh` | 独立控制面端口 `11012`，工作目录 `target/rbac-run`，日志 `/tmp/rbac`。未实测 |
| Windows 压测 | `powershell scripts/stress.ps1`、`scripts/stress2.ps1` | 默认 `http://127.0.0.1:11011`，使用 `stressadmin` 账号；CI `stress-windows.yml` 在内存峰值超过 1200 MB 时失败。未实测 |
| 独立安装器 | `cd Cocktail-install && go test ./... && go vet ./...` | 语言和交互、网络设置、运行锁、安装与回滚。真实系统服务需单独验证。 |
| 安装冒烟 | `.github/workflows/install-smoke.yml` | 构建 deb → 断言 payload 含 `cocktail-control`/`cocktail-init`/`cocktail-runtime` 与 `usr/share/cocktail/web/index.html` → 安装 → 断言 systemd 双 unit → 健康/安全头/setup → 密钥 0600 → purge。未实测 |
| 发布脚本单测 | `python3 scripts/release/test_cocktail_release.py` | 不访问网络的纯单测（规则与版本规划）；CI 中未见显式调用 |

> 注意：测试数据与端口假设（11011/11012、`/tmp` 日志、本地账号）写在脚本里；在 Windows 或已有服务占用端口时，需要读脚本确认环境变量与清理逻辑。

## Lint / 格式化

| 工具 | 命令 | 说明 |
|:---|:---|:---|
| rustfmt | `cargo fmt --all -- --check` | CI `checks.yml` 的 rust job |
| clippy | `cargo clippy -p cocktail-control -p cocktail-init -p cocktail-shared -p cocktail-unit --all-targets` | 同上；`scripts/release/rules.toml` 将 `clippy_deny_warnings` 设为 `false`，警告不阻断 |
| oxlint | `cd admin && npm run lint` | 规则见 `admin/.oxlintrc.json`；不使用 eslint |
| TypeScript | `cd admin && npm run build` 中的 `tsc -b` | 开发服务器不跑类型检查，提交前用 build 校验 |

## CI workflows

| 文件 | 触发 | 内容 |
|:---|:---|:---|
| `.github/workflows/ci.yml` | PR、手动 | 调用 `checks.yml` |
| `.github/workflows/checks.yml` | `workflow_call` | rustfmt + clippy + Rust 测试（ubuntu）；Windows 测试（`windows-latest`）；4 个 WASM 插件构建；管理端 `npm ci` + lint + build |
| [installer.yml](../.github/workflows/installer.yml) | 安装器相关 PR、推送到 main 时改动 release-tag 或 release-revision、手动触发 | Go 测试与 vet，交叉编译 Linux 和 Windows x64。在 main 上发布到指定的已有 Release，保留旧附件 |
| `.github/workflows/install-smoke.yml` | PR（`packaging/**`、`scripts/package_linux.py`、`crates/cocktail-init/**`、`crates/cocktail-control/**`、`Cargo.toml`、`Cargo.lock`、自身）；手动 | deb 构建 → 安装 → systemd/健康/权限断言 → purge |
| `.github/workflows/e2e-verify.yml` | 手动；push `main`、`feat/**` | 构建 control/init + admin → `scripts/e2e_verify.sh` → `scripts/rbac_matrix.sh` |
| `.github/workflows/windows-smoke.yml` | PR（`packaging/windows/**`、`scripts/package-windows.ps1`、`crates/cocktail-init/**`、`crates/cocktail-control/**`、`admin/**`、`Cargo.toml`、`Cargo.lock`、自身）；手动 | 构建 Windows zip，断言 payload（control/init/Start-Cocktail.cmd/web/index.html）→ 解压启动 → `/api/v1/health`、`/`、manifest、sw.js、tutorials、更新检查探活 |
| `.github/workflows/stress-windows.yml` | 手动；push `stress/**`、`feat/**`（限定路径） | Windows 压测，内存峰值 >1200 MB 失败 |
| `.github/workflows/package-linux.yml` | 手动（可覆盖 version） | 构建并上传 deb/rpm/stage tar.gz |
| `.github/workflows/dt-release.yml` | push `main`；手动（`confirm=release`） | checks → plan → 注入版本 → Linux deb/rpm/tar.gz → Windows zip → GitHub Release + 校验和 |

## 打包

### 独立终端安装器

在 `Cocktail-install/` 下运行 `go test ./...` 和 `go vet ./...`。本地构建及命令行示例见[安装器说明](../Cocktail-install/README.md#构建安装器)。安装器的修订号与面板版本分开管理。

1. 用 Windows 和 Linux 的临时目录检查安装、改端口、后台启停和卸载。单独记录 Windows SCM 和 Linux systemd 用户服务的实际验证范围。
2. 确认 `release-tag` 指向已存在的面板 Release，递增 `release-revision`，推送后检查 [Cocktail installer](https://github.com/CocktailMC/Cocktail/actions/workflows/installer.yml)。
3. 核对带修订号的两个可执行文件与专用 SHA-256 清单。更新 `get.ps1`、`get.sh` 的文件名和对应摘要，提交并推送脚本。
4. 将根 README 两条命令的原始文件 URL 固定到脚本提交的完整 SHA。同步安装器手动下载链接，再从公开地址以 `install --dry-run` 验证两端入口。不要覆盖旧版附件，旧入口仍按原摘要校验。

### Linux（deb / rpm）

```bash
python3 scripts/package_linux.py
# 常用参数：--format all|deb|rpm、--version、--arch、--skip-build、--skip-web、--nfpm
```

- 包定义在 `packaging/nfpm.yaml`；systemd unit 为 `cocktail-control.service` 与 `cocktail-runtime.service`；环境文件为 `/etc/cocktail/cocktail.env`。
- 安装冒烟断言 payload 含 `/usr/bin/cocktail-control`、`/usr/bin/cocktail-init`、`/usr/bin/cocktail-runtime` 与 `/usr/share/cocktail/web/index.html`。
- 安装路径与 systemd 细节由打包配置决定，本次审计未逐行核对（未验证）。

### Windows（zip / msi）

```powershell
.\scripts\package-windows.ps1            # 或 -Version <version>
.\scripts\package-windows-msi.ps1        # 可选：基于 WiX v7 的独立 MSI 脚本
```

- `package-windows.ps1` 总会生成 `dist/cocktail-<version>-windows-x64.zip`（便携包，数据在 exe 旁 `data\`）；找到 `candle`/`light`/`heat` 时额外生成 MSI，否则跳过并返回 0。
- zip 内容包括四个必需的程序、`cocktail.manifest.json`、`cocktail.manifest.sig`、`web/`、`cocktail.env.example`、`Start-Cocktail.cmd` 和 `README.txt`。
- `package-windows-msi.ps1` 使用 WiX v7 的 `wix.exe`，未被 CI 调用，产物与安装路径未验证。

### 发布流水线制品

发布工作流在打包后执行 `scripts/release/cocktail_release.py rename-dist`，产物命名为：

```text
Cocktail.<version>.Linux.x86_64.deb
Cocktail.<version>.Linux.x86_64.rpm
Cocktail.<version>.Linux.x86_64.tar.gz
Cocktail.<version>.Windows.x86_64.zip
SHA256SUMS
```

## 版本号

BT-D 工作树的版本口径：

| 位置 | 值 | 说明 |
|:---|:---|:---|
| `Cargo.toml` `[workspace.package] version` | `26.4.9-BT-D-01` | Cargo 可接受的 semver；`Cargo.lock` 同步 |
| `admin/package.json` / `admin/package-lock.json` 根 `version` | `26.4.9-BT-D-01` | 与 workspace 一致 |
| 产品版本（`/api/v1/health`、发布 tag / 标题） | `26Q4.09.BT-D.01` | `YYQn.MAJOR.STAGE.MINOR`，release 为 `26Q4` |
| 发布 tag | `v26Q4.09.BT-D.01` | 不含构建号 |
| 制品文件名 | `Cocktail.26Q4.09.BT-D.01+B<run_number>.*` | 构建号只出现在文件名 / 二进制 |

- 工作树 semver 到产品版本的映射：`YYQn.MAJOR.STAGE.MINOR` ↔ `YY.Q.MAJOR-STAGE-MINOR`，例如 `26Q4.09.BT-D.01` ↔ `26.4.9-BT-D-01`；`/api/v1/health` 与 `release_check` 按此解析 `AT-D` / `BT-D` / `RC-D` 与 minor ID。
- 管理端构建时由 `vite.config.ts` 注入 `__APP_VERSION__`（来自 `package.json`）与 `__BUILD_TAG__`（`git describe --tags --always`）；About 页展示规范产品版本，不直接把未格式化 semver 当产品版本。
- 发布版本由 `scripts/release/cocktail_release.py` 计算，格式为 `YYQn.MAJOR.STAGE.MINOR+BUILD`（规则见 `scripts/release/rules.toml`，tag 前缀 `v`）。
- 发布流水线在打包前调用 `cocktail_release.py set-version`，把版本写回 `Cargo.toml` 与 `admin/package.json`（`to_semver` 保留阶段与小版本号）；`scripts/release/README.md` 已同步为“**会写回** Cargo.toml / package.json”，不再保留“不写回 Cargo.toml”的旧说法。
- 发布流水线在打包阶段注入版本号。本地工作树版本与可下载标签分别核对。

## 发布流程

阶段批准与冻结规则见 [feature-freeze.md](./feature-freeze.md) 与组织规范 [release.md](https://github.com/CocktailMC/docs/blob/main/process/release.md)：DP 及之后的阶段必须由维护者书面批准，CI 不会因日期或 PR 数量自动晋级。

1. 合并 PR 到 `main`（自动 DT）或在 Actions 手动运行 **DT release**（`workflow_dispatch`）：`confirm` 必须填 `release`；`stage` 选择阶段；`bump=major` 开新的主版本（`minor` 指定小版本），`bump=minor` 在同一阶段内加小版本。
2. `checks` 通过后执行 `plan`：
   - 自动模式（push `main`）只在满足规则时发布：`rules.toml` 要求至少 2 个计入的合并 PR，且改动命中控制面/管理端/插件/打包；纯 Markdown、`design/**`、`docs/**`、`.github/**`、`logo.png`、`logo.ai` 不计入；带 `release:skip` / `dt:skip` 标签的 PR 不计入；一次流水线最多发一个 DT。自动阶段只允许 `DT`。
   - 手动模式（`--mode manual --stage <stage> --bump major|minor --minor NN`）发布 DP/AT-D/AT/BT-D/BT/RC-D/RC/GA/HF/LTS；`bump=minor` 要求本季度已有该阶段，否则失败。
3. **发布说明源文件**：非 DT 阶段必须存在 `docs/releases/<version-base>.md`（例如 `docs/releases/26Q4.09.BT-D.01.md`），否则 `plan` 失败。该文件整篇作为 GitHub Release 正文；首行必须是 H1（如 `# Cocktail Manager 26Q4.09.BT-D.01`），且含 H2 小节 `## Changes`、`## Known issues`、`## Upgrade notes`（`## Approval` 可选但推荐）；其余小节保留。DT 自动发布在无该文件时使用脚本生成的说明，有文件时覆盖并校验。BT-D 的说明文件已写好：[releases/26Q4.09.BT-D.01.md](./releases/26Q4.09.BT-D.01.md)。
4. `package-linux` 与 `package-windows` 注入版本并打包，`publish` 生成 `SHA256SUMS` 并创建 GitHub Release；已存在的 tag 不会被覆盖。
5. 新 tag 形如 `v26Q4.09.BT-D.01`，文件名额外带 `+B<build>`。发布后抽查资产大小与校验和，不替换已上传文件。

AT 发布由维护者手动触发，版本标记与发布说明校验规则见[发布工具说明](../scripts/release/README.md)。

本地试算与校验（不访问 GitHub）：

```bash
python3 scripts/release/test_cocktail_release.py
python3 scripts/release/cocktail_release.py validate '26Q4.09.BT-D.01+B1842'
python3 scripts/release/cocktail_release.py plan --mode auto --build-id 12 \
  --now 2026-10-04T00:00:00Z --fixture path/to/prs.json
```

手动阶段的 fixture 试算（例如 AT-D）见 `scripts/release/README.md`；`plan` 会在非 DT 阶段检查发布说明文件。完整规则、fixture 格式与制品命名见 `scripts/release/README.md` 与 `scripts/release/rules.toml`。

**AT-D → AT**：需满足 [acceptance.md](./acceptance.md) §14 的退出标准、完成验收报告并由维护者另行书面批准；AT-D 验收结果见 [acceptance-report.md](./acceptance-report.md)。

## 相关文档

- 架构与进程模型：[architecture.md](./architecture.md)
- 部署、环境变量与排障：[operations.md](./operations.md)
- 发布产物与安装：[../README.md](../README.md)、[operations.md](./operations.md)
- 阶段与冻结：[feature-freeze.md](./feature-freeze.md)
- 验收计划 / 结果：[acceptance.md](./acceptance.md)、[acceptance-report.md](./acceptance-report.md)
- 本版本发布说明：[releases/26Q4.09.BT-D.01.md](./releases/26Q4.09.BT-D.01.md)
- 审计事实与未验证项：`.review/doc-audit.md`
