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

> 本分支的四个程序启动前均强制验证完整发布包。请先阅读[签名与部署说明](docs/signing.md)。以下 r4 安装器仅接受由同一发布密钥签名的完整软件包。

### 一键启动安装向导

Windows x64 和 Linux x86_64 可直接运行下方命令。脚本下载 [Cocktail-install r4](Cocktail-install/README.md)，校验 SHA-256 后打开终端向导。安装预编译包无需 Python、Go、Rust 或 Node.js。也可以[手动下载安装器](Cocktail-install/README.md#手动下载)。

**Windows PowerShell** 请在可写的固定目录执行。程序和数据保存在当前目录下的 `Cocktail-portable`，维护时请回到同一目录。

```powershell
& ([scriptblock]::Create((Invoke-RestMethod -Uri 'https://raw.githubusercontent.com/CocktailMC/Cocktail/e46dfdf9c34234017af9c704316eba60b4f16238/Cocktail-install/get.ps1' -ErrorAction Stop))) --tui --install-dir "$PWD\Cocktail-portable"
```

**Linux x86_64** 需要 curl 和 sha256sum，默认安装到 `~/.local/opt/cocktail`。

```sh
script=$(curl -fsSL https://raw.githubusercontent.com/CocktailMC/Cocktail/e46dfdf9c34234017af9c704316eba60b4f16238/Cocktail-install/get.sh) && sh -c "$script" cocktail-install --tui
```

**首次安装** 用 ↑ ↓ 选择，Enter 确定，Esc 返回。选择“安装 Cocktail → 预编译安装 → 选择发行版本 → v26Q4.09.BT-D.02”，核对安装目录和版本。想在当前终端运行，可在确认页按空格开启“完成后启动”。想关闭终端后继续运行，保持该选项关闭，安装后返回主菜单按 `S`，选择“后台启动”。

**修改 IP、端口或自启方式** 再次运行相同命令，按 `S` 进入[网络与服务](Cocktail-install/README.md#网络与服务)。默认仅监听 `127.0.0.1:11011`。保存地址后重启生效。可选注册 Windows 自动服务或 Linux systemd 用户服务，详见[自动启动](Cocktail-install/README.md#自动启动)。

主菜单按 `L` 切换简体中文、繁體中文、English、Русский、Deutsch、日本語、Español、한국어 或 Français。默认识别系统语言，也可以在命令末尾加 `--lang ja` 等[语言参数](Cocktail-install/README.md#语言)。

还可选择[离线安装](Cocktail-install/README.md#离线安装)。需要从源码构建时，请先[编译并签名完整安装包](Cocktail-install/README.md#源码编译安装)，再交给 r4 离线安装。再次打开向导即可升级、回滚或卸载。

**直接安装并在前台启动** 将上方命令里的 `--tui` 替换成 `install --yes --start --version v26Q4.09.BT-D.02`，保留其余参数。只检查计划时，换成 `install --dry-run --version v26Q4.09.BT-D.02`。请保留版本参数：不指定版本时，r4 会选最新公开发行版（含预发布版），x64 安装即使取到同一个安装包，也可能把该预发布标签记录为已安装版本。

使用默认地址时，启动后打开 <http://127.0.0.1:11011> [初始化数据库和管理员](#首次部署数据库)。如已更改监听地址，请同步调整访问地址和隧道端口。远程访问可在本机运行 `ssh -L 11011:127.0.0.1:11011 user@server`。

<details>
<summary>其他安装方式：macOS、Linux deb/rpm 和自动准备编译依赖（Python 3.11+）</summary>


以下命令和参数仅适用于 Python 安装脚本。需要 Python 3.11+，Linux 和 macOS 还需要 curl。下面的命令从 GitHub 的 `main` 分支下载入口脚本，入口再获取 `scripts/install.py`。下方命令指定回环地址，便携版在当前终端前台运行。

**Linux / macOS**

```bash
curl -fsSL https://raw.githubusercontent.com/CocktailMC/Cocktail/main/scripts/install.sh | COCKTAIL_BIND=127.0.0.1:11011 sh -s -- --mode auto --start
```

**Windows PowerShell**

```powershell
$env:COCKTAIL_BIND = '127.0.0.1:11011'
& ([scriptblock]::Create((Invoke-RestMethod -Uri 'https://raw.githubusercontent.com/CocktailMC/Cocktail/main/scripts/install.ps1' -ErrorAction Stop))) --mode auto --start
```

#### Python 脚本安装方式

**交互式安装**可将上方命令末尾的 `--mode auto --start` 换成 `--tui`。已下载仓库时，在终端运行 `sh scripts/install.sh --tui` 或 `.\scripts\install.ps1 --tui`。交互终端中省略全部参数也会打开向导。

按数字并回车修改安装方式、版本或本地文件、安装目录和启动选项。Linux 还可选择系统包。回到主菜单后按回车，再输入 `y` 开始安装。输入 `q` 退出。数据库和管理员在首次启动后的网页中配置。

**无人值守安装**使用以下参数，直接跳过交互菜单。

使用 `--help` 查看参数。Python 便携安装还需 Node.js 和来自可信渠道的 `COCKTAIL_SIGNING_PUBLIC_KEY`。

默认的 `auto` 下载匹配的发布包并校验 SHA-256，找不到可用制品时停止。编译本地可信源码需要显式设置 `--source-dir .` 并配置签名密钥。

| 需求 | 传给安装脚本的参数 |
|---|---|
| 只下载发布包并启动 | `--mode download --start` |
| 编译当前仓库并启动 | `--source-dir . --start` |
| 安装指定版本 | `--mode download --version <tag>` |
| 安装本地制品 | `--archive <文件路径> --sha256 <校验值>` |
| 指定便携版安装位置 | `--install-dir <目录>` |
| Linux 通过 deb/rpm 安装系统服务 | `--system --start` |

#### 编译安装时自动准备依赖

显式本地源码构建会检查 Rust、Cargo、Node.js 和 npm，并复用已经满足要求的工具。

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

</details>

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
| Linux / macOS | `~/.local/opt/cocktail/app/start-cocktail.sh` |
| Windows 一键向导 | `.\Cocktail-portable\app\Start-Cocktail.cmd` |
| Windows 默认路径（未传 `--install-dir`） | `%LOCALAPPDATA%\Cocktail\app\Start-Cocktail.cmd` |

便携版把程序放在 `app/`，默认数据放在同级的 `data/`。r3 将监听设置保存在安装根目录的 `cocktail.bind`。启动进程的 `COCKTAIL_BIND` 优先于该文件。远程访问可通过支持 WebSocket 的 HTTPS 反向代理。详见[安全配置](docs/security.md)。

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

容器、远程节点与本地进程的能力有差异。选型前可查阅[架构与已知限制](docs/architecture.md)、[验收记录](docs/acceptance-report.md)和[版本说明](docs/releases/26Q4.09.BT-D.02.md)。

## 许可证与商标

代码按 [Apache License 2.0](LICENSE) 发布，版权与归属见 [NOTICE](NOTICE)。Cocktail、CocktailMC 及项目标识的使用不得暗示官方认可。Minecraft 属于 Mojang Studios / Microsoft，本项目与其无隶属或背书关系。
