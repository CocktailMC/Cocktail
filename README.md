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

### 一键启动安装向导

Windows x64 和 Linux x86_64 可使用 [Cocktail-install](Cocktail-install/README.md)。命令会下载独立安装器，核对 SHA-256 后打开多语言 TUI。安装预编译包无需 Python、Go、Rust 或 Node.js。

**Windows PowerShell** 请在可写的固定目录执行。程序和数据保存在当前目录下的 `Cocktail-portable`，维护时请回到同一目录。

```powershell
& ([scriptblock]::Create((Invoke-RestMethod -Uri 'https://raw.githubusercontent.com/CocktailMC/Cocktail/fb1a13a05d10b114f9df13cdddf709ba907a2109/Cocktail-install/get.ps1' -ErrorAction Stop))) --tui --install-dir "$PWD\Cocktail-portable"
```

**Linux x86_64** 需要 curl 和 sha256sum，默认安装到 `~/.local/opt/cocktail`。

```sh
script=$(curl -fsSL https://raw.githubusercontent.com/CocktailMC/Cocktail/fb1a13a05d10b114f9df13cdddf709ba907a2109/Cocktail-install/get.sh) && sh -c "$script" cocktail-install --tui
```

主菜单按 `L` 切换简体中文、繁體中文、English、Русский、Deutsch、日本語、Español、한국어 或 Français。默认识别系统语言，也可以在命令末尾加 `--lang ja` 等[语言参数](Cocktail-install/README.md#语言)。

用 ↑ ↓ 选择，Enter 确定，Esc 返回。在“安装 Cocktail”中选择预编译包、在线源码、本地源码或离线包。确认页按空格可切换安装后启动。源码安装需预先准备编译环境。再次运行同一命令即可升级、回滚或卸载。

**直接安装并启动** 将上方命令里的 `--tui` 替换成 `install --yes --start`，保留其余参数。默认选择最新公开版本，含预发布版。可加 `--stable` 仅选正式版，或用 `--version v26Q4.08.AT.01` 指定版本。只检查计划可用 `install --dry-run`。

启动后打开 <http://127.0.0.1:11011> 初始化数据库和管理员。远程访问可在本机运行 `ssh -L 11011:127.0.0.1:11011 user@server`。

### Python 安装脚本（macOS、系统服务和自动准备依赖）

以下命令和参数仅适用于 Python 安装脚本。需要 Python 3.11+，Linux 和 macOS 还需要 curl。下面的命令从 GitHub 的 `main` 分支下载入口脚本，入口再获取 `scripts/install.py`。首次启动仅监听本机，便携版在当前终端前台运行。

**Linux / macOS**

```bash
curl -fsSL https://raw.githubusercontent.com/CocktailMC/Cocktail/main/scripts/install.sh | COCKTAIL_BIND=127.0.0.1:11011 sh -s -- --mode auto --start
```

**Windows PowerShell**

```powershell
$env:COCKTAIL_BIND = '127.0.0.1:11011'
& ([scriptblock]::Create((Invoke-RestMethod -Uri 'https://raw.githubusercontent.com/CocktailMC/Cocktail/main/scripts/install.ps1' -ErrorAction Stop))) --mode auto --start
```

打开 <http://127.0.0.1:11011>。如果你在远程服务器上安装，可在自己的电脑上执行 `ssh -L 11011:127.0.0.1:11011 user@server`，把 `user@server` 换成实际登录信息，再打开同一地址。

#### Python 脚本安装方式

**交互式安装**可将上方命令末尾的 `--mode auto --start` 换成 `--tui`。已下载仓库时，在终端运行 `sh scripts/install.sh --tui` 或 `.\scripts\install.ps1 --tui`。交互终端中省略全部参数也会打开向导。

按数字并回车修改安装方式、版本或本地文件、安装目录和启动选项。Linux 还可选择系统包。回到主菜单后按回车，再输入 `y` 开始安装。输入 `q` 退出。数据库和管理员在首次启动后的网页中配置。

**无人值守安装**使用以下参数，直接跳过交互菜单。

将上述命令末尾的 `--mode auto --start` 换成表中的参数即可。换成 `--help` 可以先查看帮助。使用 `--mode source --start` 可从 GitHub 拉取源码并在本机编译。

默认的 `auto` 会优先下载与平台匹配的发布包并校验 SHA-256。自动选择版本时会包含预发布版。缺少匹配制品时，安装器会尝试从源码编译。要使用本仓库当前代码，请显式指定 `--source-dir .`。

| 需求 | 传给安装脚本的参数 |
|---|---|
| 只下载发布包并启动 | `--mode download --start` |
| 编译当前仓库并启动 | `--source-dir . --start` |
| 安装指定版本 | `--mode download --version <tag>` |
| 安装本地制品 | `--archive <文件路径> --sha256 <校验值>` |
| 指定便携版安装位置 | `--install-dir <目录>` |
| Linux 通过 deb/rpm 安装系统服务 | `--system --start` |

#### 编译安装时自动准备依赖

`--mode source`、`--source-dir` 和 `auto` 回退编译时会检查 Rust、Cargo、Node.js 和 npm。已满足要求的工具会直接复用。下载成品和安装本地包时跳过这一步。

| 平台 | Rust | Node.js 与 npm |
|---|---|---|
| Windows x64 / ARM64 | 下载对应架构的 MSVC 版 rustup，校验 SHA-256 后安装 stable | 通过 `winget install --id OpenJS.NodeJS.LTS --exact` 安装，系统可能弹出权限确认 |
| Linux / macOS | 通过 HTTPS 获取 `sh.rustup.rs`，安装 stable | 下载并校验官方 Node.js 22 压缩包，仅供本次编译使用，需 Python 3.11.4+ |

如果已有 rustup 但 Rust 或 Cargo 低于 1.85，安装器会安装 stable 并在本次编译中使用。已有 Node.js 20.19+（20.x）或 22.12+ 且 npm 可运行时，跳过 Node.js 安装。

远程拉取源码需要 Git。请提前准备系统编译工具，Windows 使用 Visual Studio C++ Build Tools 和 Windows SDK，Linux 使用发行版的 C/C++ 构建工具，macOS 使用 Xcode Command Line Tools。Windows 自动安装 Node.js 还需要可用的 winget。详见[开发指南](docs/development.md)。

#### 从本地仓库安装

仓库内的入口会优先使用同目录的 `install.py`。以下命令在仓库根目录执行，适合验证本地修改。

```bash
COCKTAIL_BIND=127.0.0.1:11011 sh scripts/install.sh --source-dir . --start
```

```powershell
$env:COCKTAIL_BIND = '127.0.0.1:11011'
.\scripts\install.ps1 --source-dir . --start
```

离线部署时，将对应平台的入口脚本与 `install.py` 放在同一目录，使用 `--archive` 指向本地安装包并用 `--sha256` 校验。

### 首次部署数据库

1. 进入向导的“数据库”页，按下表选择存储方式。
2. 点击“检测并继续”。外部数据库需要先创建专用空库，并授权账号建表、建索引和读写数据。
3. 填写面板名称、最高管理员账号和密码，点击“安装并进入”。此时才会初始化表结构并创建管理员。
4. 打开 [健康接口](http://127.0.0.1:11011/api/v1/health)，确认 `status` 为 `ok`、`setup_required` 为 `false`，并核对 `database_kind`。

| 数据库 | 适用场景 | 向导中填写 |
|---|---|---|
| PostgreSQL（推荐） | 需要独立维护数据库或配置主备 | 主库连接地址，可选只读备库地址 |
| SQLite | 单机快速体验或小型部署 | 选择后自动创建本地文件 |
| MySQL | 已有 MySQL 运维环境 | 主库连接地址，可选只读备库地址 |

主备部署需要数据库高可用系统负责复制、隔离旧主库和晋升备库。Cocktail 检查集群标识与写入角色，自动连接可写节点。已有 SQLite 部署升级后沿用原库。连接示例、切换验证和恢复步骤见[数据库运维](docs/operations.md#首次部署数据库与主备切换)。

### 下次启动

| 便携安装 | 默认启动文件 |
|---|---|
| Linux / macOS | `~/.local/opt/cocktail/app/start-cocktail.sh` |
| Windows 一键向导 | `.\Cocktail-portable\app\Start-Cocktail.cmd` |
| Windows 默认路径（未传 `--install-dir`） | `%LOCALAPPDATA%\Cocktail\app\Start-Cocktail.cmd` |

便携版把程序放在 `app/`，默认数据放在同级的 `data/`。上面的监听地址只对设置了变量的进程生效。长期运行时请在启动环境中配置 `COCKTAIL_BIND`，远程访问可通过支持 WebSocket 的 HTTPS 反向代理。详见[安全配置](docs/security.md)。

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

当前版本为 AT 验收测试版。Linux 本地部署及 aarch64 实机尚未验证。数据库主备只覆盖数据库连接切换。控制面、运行时和实例文件仍需各自的恢复方案。实例 ZIP 只覆盖实例文件，整机恢复还需要数据库、部署配置和密钥。

容器、远程节点与本地进程的能力有差异。选型前可查阅[架构与已知限制](docs/architecture.md)、[验收记录](docs/acceptance-report.md)和[版本说明](docs/releases/26Q4.08.AT.01.md)。

## 许可证与商标

代码按 [Apache License 2.0](LICENSE) 发布，版权与归属见 [NOTICE](NOTICE)。Cocktail、CocktailMC 及项目标识的使用不得暗示官方认可。Minecraft 属于 Mojang Studios / Microsoft，本项目与其无隶属或背书关系。
