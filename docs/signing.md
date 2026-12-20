# Cocktail 组件签名与部署

## 启动条件

四个入口 `cocktail-control`、`cocktail-init`、`cocktail-runtime`、`cocktail-agent` 都要求完整的签名发行包。即使只运行 Agent，也需要另外三个程序和管理端。直接运行未签名的 Cargo 产物、旧包或单独拷贝的程序会返回退出码 78。没有跳过验签的环境变量、调试模式或命令行参数。

程序先用编译时固定的 Ed25519 公钥验证 `cocktail.manifest.sig` 对 `cocktail.manifest.json` 原始字节的签名，再逐文件核对 SHA-256。清单列出四个程序、`web/` 下的所有文件和可选的 `plugins/<目录>/` 下的所有文件。每个插件需要 `plugin.json` 和 `plugin.wasm`。管理端和插件从校验过的内存副本读取。旧的 `data/extensions` 目录不能再放插件代码。内嵌 7z 由所在程序的签名覆盖，已有缓存必须与内嵌内容完全一致。

控制端启动和重连时核对 init 或 runtime 报告的清单摘要，拒绝混用不同构建。这个比对用于发现版本混用，不能当作对远端进程的密码学身份证明。程序启动后不会持续扫描全部文件。更新应停止所有相关进程，整体替换发布目录并重启。升级后若旧 7z 缓存不匹配，先停服，核实并移走数据目录下的 `runtime/7z` 缓存，再启动。

## 构建与密钥

签名工具需要 Node.js 22 或更新版。只在可信发布机创建密钥，目录需预先存在并限制为发布账户可访问。私钥是 PKCS#8 PEM，公钥是 64 位十六进制字符串。不要把私钥或包含私钥的配置复制到部署目录、Git 仓库或日志。以下 PowerShell 命令在仓库根目录运行，首次生成后保存公钥以便独立核对。

```powershell
$env:COCKTAIL_SIGNING_KEY_FILE = 'E:\private\cocktail-release.pem'
# 仅首次执行，拒绝覆盖已有密钥
node scripts/sign-components.mjs keygen $env:COCKTAIL_SIGNING_KEY_FILE
$env:COCKTAIL_SIGNING_PUBLIC_KEY = node scripts/sign-components.mjs public
./scripts/package-windows.ps1
./Cocktail-install/build.ps1
```

Linux 在准备好同一对密钥的环境中运行 `python3 scripts/package_linux.py`。该脚本使用 `usr/bin/` 存放程序和清单，网页位于 `usr/share/cocktail/web/`。Windows 便携包将 `web/` 与程序并列。使用 Go 安装器时，安装器和目标发布包必须使用同一公钥。安装器及其复制出的 `cocktail-host` 使用独立的 Ed25519 签名，签名追加在文件末尾。安装器拒绝直接安装未签名源码构建，请先打包签名，再用 `--archive` 和 `--sha256` 安装。

自定义便携包需要在设置公钥后编译四个程序。在全新的空目录中放入四个编译结果、管理端构建输出和经审核的插件，再执行以下命令。签名工具不会覆盖已有清单。

```powershell
node scripts/sign-components.mjs bundle .\stage
node scripts/sign-components.mjs verify .\stage
$env:COCKTAIL_SIGNING_KEY_FILE = $null
$env:COCKTAIL_SIGNING_KEY_PEM = $null
$env:COCKTAIL_WEB_ROOT = (Resolve-Path .\stage\web).Path
.\stage\cocktail-control.exe --verify-components
```

独立的 Node 验证命令和 Python 便携安装器从受信渠道取得 `COCKTAIL_SIGNING_PUBLIC_KEY`。运行程序只使用编译时的公钥。若设置了 `COCKTAIL_WEB_ROOT`、`COCKTAIL_PLUGIN_DIR`、`COCKTAIL_INIT_PATH` 或 `COCKTAIL_RUNTIME_PATH`，必须指向签名包对应位置。验证失败请恢复完整、可信的发布包，切勿对来源不明的文件重新签名。

GitHub Actions 发布需要配置变量 `COCKTAIL_SIGNING_PUBLIC_KEY` 和机密 `COCKTAIL_SIGNING_KEY_PEM`。限制机密只供受信发布流程访问。轮换时需同时更新公钥、重新编译全部组件和安装器并重新签名。旧公钥的安装器无法安装新密钥签发的包。

## 多架构发布和部署

`dt-release.yml` 在 Linux 和 Windows 上分别运行 x86_64 和 AArch64 构建。Linux 生成 deb、rpm、tar.gz，Windows 生成 ZIP。可选的 WiX MSI 模板仅适用于 x64。每组在签名前检查四个程序的 ELF 或 PE 架构，随后构建同密钥安装器，用该安装器在临时目录离线安装归档并执行四个入口的 `--verify-components`。发布作业检查两套文件齐全后生成统一的 `SHA256SUMS`。架构名称和下载方式见[快速开始](../README.md#快速开始)。

本机构建时使用对应架构的原生 Rust 工具链。Linux 可用 `python3 scripts/package_linux.py --arch aarch64`，Windows 可用 `./scripts/package-windows.ps1 -Arch aarch64`。架构参数只用于检查和标记产物。`Cocktail-install/build.ps1` 使用 Go 交叉构建两个平台的四个签名安装器，文件名带 `-aarch64` 的是 ARM64 版本。

离线安装只向安装器传入归档路径和独立核对过的摘要。Python 便携安装还需同目录的 `sign-components.mjs` 及可信公钥。Linux 系统包交给系统包管理器安装，安装前另行核对包来源与摘要。服务启动时仍会验证组件。新旧架构或签名密钥切换时请先停止服务，独立备份数据库和数据目录，在新目录验证全套程序后再迁移。

## 代理下载和校验

[代理下载](../README.md#下载加速)只改变公开发行文件的传输路径。安装器的预期 SHA-256 由使用者从可信渠道取得。在线安装时，如果 GitHub API 给出应用包摘要，安装器会比对它与同版 `SHA256SUMS` 中的值。若 API 没有应用包摘要，安装器直接从 GitHub 读取校验清单。校验和签名均须通过。自建环境可以设置 `COCKTAIL_GH_PROXY=0` 禁用代理。请勿通过代理分发私钥或用代理提供的文件替换可信公钥。

## 验证与边界

- `node scripts/test-signed.mjs` 用独立临时密钥构建测试包，执行完整性测试及 Rust 测试。普通未签名的 `cargo test` 只验证子进程拒绝启动。要覆盖真实 IPC 流程，请使用该脚本。
- `node scripts/test-signed.mjs <便携目录> [签名安装器]` 在临时副本上验证缺件、篡改、未签名插件和错误路径。测试不使用发布私钥。
- 该机制保护 Cocktail 自身随包程序、网页和 WASM 插件。玩家服务器、外部 Java、容器、用户模组、配置和业务数据不纳入清单。外层启动脚本、操作系统和包管理器需要单独保护。
- 操作系统先装载入口程序，程序才能自检。请通过可信渠道分发安装器与公钥，限制安装目录写权限。应用内验签无法阻止攻击者将入口和验签逻辑整体替换，也不阻止回滚到同一密钥签发的旧版本。需要在执行前拦截时，另行部署操作系统代码签名与应用控制策略。
