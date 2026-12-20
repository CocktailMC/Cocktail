<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="logo-dark.svg">
    <img src="logo.svg" width="360" alt="Cocktail Manager">
  </picture>
</p>

<h1 align="center">Cocktail Manager</h1>

Cocktail Manager 是一个自托管的 Minecraft 服务器管理面板。一台主机可以运行多个实例，你可以在浏览器里安装服务端、查看日志、执行命令、安排备份并恢复世界。也可以把其他常驻进程或容器注册为 Unit，通过 Job 跟踪操作结果。

[快速开始](#快速开始) · [运维手册](docs/operations.md) · [API 参考](docs/api.md) · [开发指南](docs/development.md) · [全部文档](docs/README.md)

## 快速开始

### Linux 一键安装

在 Linux ARM64 或 x86_64 的交互式终端用普通用户执行以下命令。需要 `curl` 和 `sha256sum`。命令从 [Gitee 国内源](https://gitee.com/cocktailmc/cocktail-panel) 取得固定版本的脚本，校验后下载对应架构的签名 Go 安装器，打开 **Cocktail-install** 主菜单。选择“安装 Cocktail”后按 Enter，按提示选择来源和安装目录，确认后才会安装。再次运行可管理已有安装。

```sh
(set -e; f=$(mktemp); trap 'rm -f "$f"' EXIT; curl -fsSL --retry 2 https://gitee.com/cocktailmc/cocktail-panel/raw/c27f070ab802f84cd3a7a1eef6363ffe16dc71e8/Cocktail-install/install.sh -o "$f"; echo "ce622be80bee74e10a1eece12d0709112662b595ca5899c17f981547c4cf82ab  $f" | sha256sum -c -; sh "$f")
```

打开菜单无需访问 GitHub API 或 Raw。向导内的在线版本查询需要 GitHub API。若无法连接，可选择“本地离线安装”，或将上面最后的 `sh "$f"` 改成 `sh "$f" --auto`，下载下表中的固定版本、自动安装并在前台启动。默认监听 `127.0.0.1:11011`。参见[安装选项](Cocktail-install/README.md#linux-一键安装)。

| Linux 架构 | 应用版本 | 默认安装目录 |
|---|---|---|
| ARM64 / AArch64 | 26Q4.10.DT.01 ARM64 测试版，独立测试签名 | `~/Cocktail-arm64-preview` |
| x86_64 / AMD64 | 26Q4.09.BT-D.02+B66，使用配套的 r4 安装器 | `~/.local/opt/cocktail` |

### 多平台签名发行包

本分支要求[完整的签名发行包](docs/signing.md)。从下一版起，[发布页](https://github.com/CocktailMC/Cocktail/releases)将提供下表中的安装器和应用包。选择同一发布下匹配系统和处理器的两个文件，按可信的 `SHA256SUMS` 分别核对摘要。旧版 r3、r4 安装器和未签名包不适用于本分支。

| 主机 | 安装器 | 应用包后缀 |
|---|---|---|
| Windows x64 | `Cocktail.install.Windows.x86_64.exe` | `.Windows.x86_64.zip` |
| Windows ARM64 | `Cocktail.install.Windows.aarch64.exe` | `.Windows.aarch64.zip` |
| Linux x86_64 | `Cocktail.install.Linux.x86_64` | `.Linux.x86_64.tar.gz` |
| Linux ARM64 | `Cocktail.install.Linux.aarch64` | `.Linux.aarch64.tar.gz` |

### 下载加速

本分支的引导脚本以及新构建的 Go 和 Python 安装器优先从 [Gitee 发行版](https://gitee.com/cocktailmc/cocktail-panel/releases) 下载公开附件。附件暂缺或传输失败时依次尝试 GH-Proxy 和 GitHub 直连。摘要或签名不符时停止。设置 `COCKTAIL_GH_PROXY=0` 可跳过镜像和代理。版本查询仍需直连 GitHub API。[下载与校验说明](Cocktail-install/README.md#下载加速) · [镜像自动化](scripts/release/README.md#gitee-同步)

国内用户可运行 `git clone https://gitee.com/cocktailmc/cocktail-panel.git` 获取主分支，或在 clone 时加上 `-b codex/strict-component-signing` 获取本开发分支。已取得本版源码的用户也可以在仓库根目录运行下列命令。输入带 `v` 的发布标签，以及可信 `SHA256SUMS` 中本机**安装器**对应的 64 位摘要。脚本自动选择 x86_64 或 AArch64。

**Windows PowerShell**

```powershell
$env:COCKTAIL_RELEASE_TAG = Read-Host '发布标签'
$env:COCKTAIL_INSTALLER_SHA256 = Read-Host 'Windows 安装器 SHA-256'
.\Cocktail-install\get.ps1 --tui
```

**Linux 终端**

```sh
printf '发布标签 > '; read -r COCKTAIL_RELEASE_TAG
printf 'Linux 安装器 SHA-256 > '; read -r COCKTAIL_INSTALLER_SHA256
export COCKTAIL_RELEASE_TAG COCKTAIL_INSTALLER_SHA256
sh Cocktail-install/get.sh --tui
```

### 签名安装向导

将核对过的安装器重命名为 `Cocktail-install.exe` 或 `Cocktail-install`。使用普通账号，在仅该账号可写的目录安装。Windows PowerShell 和 Linux 终端分别运行下列命令。

```powershell
.\Cocktail-install.exe --tui
```

```sh
chmod +x ./Cocktail-install
./Cocktail-install --tui
```

选择“安装 Cocktail → 本地离线安装”，输入应用包路径及其 SHA-256，核对安装位置后确认。要在当前终端运行，按空格选中“完成后启动”。启动后访问 <http://127.0.0.1:11011>。在线安装可选择同一签名密钥发布的版本。详见[命令行、升级与回滚](Cocktail-install/README.md)。

Linux 两种架构还提供 deb 和 rpm。自行构建请按[签名与部署](docs/signing.md)在可信的构建环境完成打包。使用 Python 安装器时从同一源码版本取得完整 `scripts/` 目录，便携安装依赖 Python 3.11+、Node.js 22+ 和从可信渠道获取的 `COCKTAIL_SIGNING_PUBLIC_KEY`。

### 首次部署数据库

1. 在浏览器中进入首次设置向导的“数据库”页，按下表选择存储方式。
2. 点击“检测并继续”。外部数据库需要先创建专用空库，并授权账号建表、建索引和读写数据。
3. 填写面板名称、最高管理员账号和密码，点击“安装并进入”。此时才会初始化表结构并创建管理员。
4. 使用默认地址时，打开 [健康接口](http://127.0.0.1:11011/api/v1/health)，确认 `status` 为 `ok`、`setup_required` 为 `false`，并核对 `database_kind`。

| 数据库 | 适用场景 | 向导中填写 |
|---|---|---|
| PostgreSQL（推荐） | 需要独立维护数据库或配置主备 | 主库连接地址，可选只读备库地址 |
| SQLite | 单机快速体验或小型部署 | 选择后自动创建本地文件 |
| MySQL | 已有 MySQL 运维环境 | 主库连接地址，可选只读备库地址 |

主备部署需要数据库高可用系统负责复制、隔离旧主库和晋升备库。Cocktail 检查集群标识与写入角色，自动连接可写节点。已有 SQLite 部署升级后沿用原库。连接示例、切换验证和恢复步骤见[数据库运维](docs/operations.md#首次部署数据库与主备切换)。

### 下次启动

使用后台模式请在向导中按 `S` 查看状态并启动。已注册服务时，同一入口控制系统服务。下表中的脚本用于前台运行，请勿重复启动同一安装。

| 便携安装 | 默认启动文件 |
|---|---|
| Linux | `~/.local/opt/cocktail/app/start-cocktail.sh` |
| Windows 默认路径（未传 `--install-dir`） | `%LOCALAPPDATA%\Cocktail\app\Start-Cocktail.cmd` |

便携版把程序放在 `app/`，默认数据放在同级的 `data/`。安装器将监听设置保存在安装根目录的 `cocktail.bind`。启动进程的 `COCKTAIL_BIND` 优先于该文件。远程访问可通过支持 WebSocket 的 HTTPS 反向代理。详见[安全配置](docs/security.md)。

## 管理服务器

| 任务 | 操作与注意事项 |
|---|---|
| 创建 Minecraft 实例 | 选择节点、核心、版本和运行方式，检查 Java、端口和 EULA，再启动实例并查看控制台日志。 |
| 维护世界和文件 | 在修改配置或重置世界前创建备份。恢复前停止实例，预留解压和自动快照所需空间。 |
| 自动执行操作 | 用计划任务安排备份、重启和命令。计划任务与实例快照保存在数据库中。 |
| 管理内容和扩展 | 从 Modrinth、Hangar、Spiget 获取内容。扩展中心管理面板插件，安装前核对来源和权限。 |
| 接入脚本 | 通过 [HTTP API 和 WebSocket](docs/api.md) 查询状态。机器令牌具有最高管理员权限，插件使用受限令牌。 |
| 管理其他服务 | 通过 [Unit 与 Job](docs/units.md) 配置进程或容器，跟踪启动、停止、取消和超时。 |

## 部署边界

当前版本为 BT-D 开发者稳定性测试版。r3 的后台启停和端口切换已在 Windows x64 与 WSL 中的 Rocky Linux x86_64 验证。Linux systemd 用户服务已验证注册、启停和移除。Windows SCM 注册、实际开机自启、原生 Linux 部署和 aarch64 实机仍待验证。数据库主备只覆盖数据库连接切换。控制面、运行时和实例文件仍需各自的恢复方案。实例 ZIP 只覆盖实例文件，整机恢复还需要数据库、部署配置和密钥。

容器、远程节点与本地进程的能力有差异。选型前可查阅[架构与已知限制](docs/architecture.md)、[验收记录](docs/acceptance-report.md)和[版本说明](docs/releases/26Q4.09.BT-D.01.md)。

## 许可证与商标

代码按 [Apache License 2.0](LICENSE) 发布，版权与归属见 [NOTICE](NOTICE)。Cocktail、CocktailMC 及项目标识的使用不得暗示官方认可。Minecraft 属于 Mojang Studios / Microsoft，本项目与其无隶属或背书关系。
