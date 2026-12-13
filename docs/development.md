# 开发指南

本文覆盖本地构建、运行、测试、lint、CI、打包、版本号与发布流程。事实来源为当前工作树与 `.review/doc-audit.md`（2026-12-13）；**CI 命令来自 workflow 定义，本次审计为只读，未实际执行**，绿/红状态以 Actions 运行结果为准。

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
# 控制面（default-run = cocktail-control），默认监听 0.0.0.0:11011
cargo run -p cocktail-control

# 管理端开发服务器（另开终端）
cd admin
npm install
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
| Rust 单测 | `cargo test -p cocktail-control -p cocktail-init -p cocktail-shared -p cocktail-unit` | CI 在 `ubuntu-latest` 与 `windows-latest` 各跑一次；本次未运行，测试数量未在本文件断言 |
| E2E | `bash scripts/e2e_verify.sh` | 需要先构建 `target/release/cocktail-control`、`target/release/cocktail-init` 与 `admin/dist`；脚本设置 `COCKTAIL_BIND=127.0.0.1:11011`、`COCKTAIL_WEB_ROOT=admin/dist`；工作目录 `target/e2e-run`，日志 `/tmp/e2e`；失败以非 0 退出。未实测 |
| RBAC 矩阵 | `bash scripts/rbac_matrix.sh` | 独立控制面端口 `11012`，工作目录 `target/rbac-run`，日志 `/tmp/rbac`。未实测 |
| Windows 压测 | `powershell scripts/stress.ps1`、`scripts/stress2.ps1` | 默认 `http://127.0.0.1:11011`，使用 `stressadmin` 账号；CI `stress-windows.yml` 在内存峰值超过 1200 MB 时失败。未实测 |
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
| `.github/workflows/install-smoke.yml` | PR（`packaging/**`、`scripts/package_linux.py`、`crates/cocktail-init/**`、`crates/cocktail-control/**`、`Cargo.toml`、`Cargo.lock`、自身）；手动 | deb 构建 → 安装 → systemd/健康/权限断言 → purge |
| `.github/workflows/e2e-verify.yml` | 手动；push `main`、`feat/**` | 构建 control/init + admin → `scripts/e2e_verify.sh` → `scripts/rbac_matrix.sh` |
| `.github/workflows/windows-smoke.yml` | PR（`packaging/windows/**`、`scripts/package-windows.ps1`、`crates/cocktail-init/**`、`crates/cocktail-control/**`、`admin/**`、`Cargo.toml`、`Cargo.lock`、自身）；手动 | 构建 Windows zip，断言 payload（control/init/Start-Cocktail.cmd/web/index.html）→ 解压启动 → `/api/v1/health`、`/`、manifest、sw.js、tutorials、更新检查探活 |
| `.github/workflows/stress-windows.yml` | 手动；push `stress/**`、`feat/**`（限定路径） | Windows 压测，内存峰值 >1200 MB 失败 |
| `.github/workflows/package-linux.yml` | 手动（可覆盖 version） | 构建并上传 deb/rpm/stage tar.gz |
| `.github/workflows/dt-release.yml` | push `main`；手动（`confirm=release`） | checks → plan → 注入版本 → Linux deb/rpm/tar.gz → Windows zip → GitHub Release + 校验和 |

## 打包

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
- zip 内容：`cocktail-control.exe`、`cocktail-init.exe`、可选的 `cocktail-runtime.exe`/`cocktail-agent.exe`、`web/`、`cocktail.env.example`、`Start-Cocktail.cmd`、`README.txt`。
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

- 单一来源：workspace `Cargo.toml` 的 `[workspace.package] version = "26.4.11-DP"`；`admin/package.json` 保持同值。
- 管理端构建时由 `vite.config.ts` 注入 `__APP_VERSION__`（来自 `package.json`）与 `__BUILD_TAG__`（`git describe --tags --always`）。
- 控制面 `/api/v1/health` 把 semver 转成 Cocktail 展示格式：`26.4.11-DP` → `26Q4.11.DP`。
- 发布版本由 `scripts/release/cocktail_release.py` 计算，格式为 `YYQn.MAJOR.STAGE.MINOR+BUILD`（规则见 `scripts/release/rules.toml`，tag 前缀 `v`）。
- 发布流水线在打包前调用 `cocktail_release.py set-version`，把版本写回 `Cargo.toml` 与 `admin/package.json`。
- 注意：`scripts/release/README.md` 里“版本不写回 Cargo.toml”的说法与当前 workflow（显式调用 `set-version`）不一致；以 workflow 与脚本实现为准（待维护者确认哪边是意图）。

## 发布流程

1. 合并 PR 到 `main`（自动 DT）或在 Actions 手动运行 **DT release**（`workflow_dispatch`，`confirm` 必须填 `release`，可选 `stage`、`bump`、`minor`）。
2. `checks` 通过后执行 `plan`：
   - 自动模式（push `main`）只在满足规则时发布：`rules.toml` 要求至少 2 个计入的合并 PR，且改动命中控制面/管理端/插件/打包；纯 Markdown、`design/**`、`docs/**`、`.github/**`、`logo.png`、`logo.ai` 不计入；带 `release:skip` / `dt:skip` 标签的 PR 不计入；一次流水线最多发一个 DT。
   - 自动阶段只允许 `DT`；DP/AT/BT/RC/GA/HF/LTS 等需手动触发。
3. `package-linux` 与 `package-windows` 注入版本并打包，`publish` 生成 `SHA256SUMS` 并创建 GitHub Release；已存在的 tag 不会被覆盖。
4. 新 tag 形如 `v26Q4.01.DT.01`，文件名额外带 `+B<build>`。

本地试算与校验（不访问 GitHub）：

```bash
python3 scripts/release/test_cocktail_release.py
python3 scripts/release/cocktail_release.py validate '26Q4.18.AT-D.03+B1842'
python3 scripts/release/cocktail_release.py plan --mode auto --build-id 12 \
  --now 2026-10-04T00:00:00Z --fixture path/to/prs.json
```

完整规则、fixture 格式与制品命名见 `scripts/release/README.md` 与 `scripts/release/rules.toml`。

## 相关文档

- 架构与进程模型：[architecture.md](./architecture.md)
- 部署、环境变量与排障：[operations.md](./operations.md)
- 发布产物与安装：[../README.md](../README.md)、[operations.md](./operations.md)
- 审计事实与未验证项：`.review/doc-audit.md`
