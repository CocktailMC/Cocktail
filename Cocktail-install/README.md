# Cocktail-install

Windows / Linux 独立终端安装器。直接运行打开多语言 TUI，也可用参数执行无人值守任务。预编译包和离线包安装不需要 Python、Go、Rust 或 Node.js。

[一键启动命令](../README.md#一键启动安装向导)适用于 Windows x64 和 Linux x86_64。可将命令中的 `--tui` 换为下方子命令及参数。

## 语言

主菜单按 `L` 打开 Language，使用 ↑ ↓ 或数字键选择，Enter 应用到当前会话。语言包内置，可离线切换。使用 `--lang` 指定本次语言，或设置环境变量 `COCKTAIL_INSTALL_LANG` 供后续启动使用。

| 语言 | 参数 | 语言 | 参数 | 语言 | 参数 |
|---|---|---|---|---|---|
| 简体中文 | zh-CN | 繁體中文 | zh-TW | English | en |
| Русский | ru | Deutsch | de | 日本語 | ja |
| Español | es | 한국어 | ko | Français | fr |

```sh
./Cocktail-install --lang ja
./Cocktail-install --lang fr --help
./Cocktail-install install --lang de --dry-run
```

默认按 `COCKTAIL_INSTALL_LANG`、`LC_ALL`、`LC_MESSAGES`、`LANG` 的顺序识别。Windows 还会读取系统区域设置。未匹配时使用英语。系统错误、Git、Cargo、npm 和启动后的服务日志沿用对应工具的语言。

## 启动向导

Windows PowerShell 运行 `.\Cocktail-install.exe`。Linux 首次运行先执行 `chmod +x ./Cocktail-install`，再执行 `./Cocktail-install`。也可以用 `--tui --install-dir <路径>` 指定初始位置。建议使用普通用户和仅本账号可写的目录。

Windows 默认目录拒绝访问时，可用同目录的 `Cocktail-portable.cmd` 启动向导。程序和数据保存在安装器旁的 `Cocktail-portable` 目录。后续维护也请使用此入口，清理构建目录前请先移走整个便携目录。

用 ↑ ↓ 或 J K 选择，Enter 确定，Esc 返回。数字键 1–9 定位菜单项，版本列表支持 PgUp / PgDn。安装确认页按空格切换完成后启动。编译时可查看进度与最近日志，Esc 请求取消。已开始切换目录时会先完成切换或恢复。

1. **更改安装目录**可切换管理位置。首次使用建议保留默认目录。
2. **安装 Cocktail** 提供预编译、从 GitHub 编译、编译本地源码、本地离线安装四种方式。
3. 在线安装可选最新版本、正式版、历史版本或手动标签。列表显示发布日期、预发布状态及本机是否有预编译包。源码模式还可选 main。
4. 核对路径、来源、版本和校验值。完成后可立即启动，打开 <http://127.0.0.1:11011> 初始化管理员和数据库。
5. 已安装时，可查看详情、启动服务、升级、回滚或卸载。回滚和卸载的默认选项均为取消。

## 命令行

下列命令使用 Linux 文件名。Windows 请替换为 `.\Cocktail-install.exe`。写入操作默认询问，自动化时传 `--yes`。使用 `--dry-run` 检查计划，不下载安装包、不编译、不改动安装位置。运行 `--help` 查看选项。

| 操作 | 命令 |
|---|---|
| 最新公开版本，含预发布 | `./Cocktail-install install --start` |
| 列出最近 100 个发布记录 | `./Cocktail-install list` |
| 仅最新正式版 | `./Cocktail-install install --stable` |
| 指定预编译包 | `./Cocktail-install install --mode download --version v26Q4.08.AT.01 --yes` |
| 检查编译工具路径 | `./Cocktail-install doctor` |
| 编译官方版本 | `./Cocktail-install install --mode source --version v26Q4.08.AT.01` |
| 编译开发分支 | `./Cocktail-install install --mode source --version main` |
| 编译本地工作区 | `./Cocktail-install install --source-dir /path/to/Cocktail` |
| 查看当前版本及备份 | `./Cocktail-install status` |
| 前台运行 | `./Cocktail-install start` |
| 升级到指定版本 | `./Cocktail-install upgrade --version v26Q4.08.AT.01` |
| 回滚到最近程序备份 | `./Cocktail-install rollback` |
| 选择程序备份 | `./Cocktail-install rollback --backup <status中列出的目录名>` |
| 卸载当前程序 | `./Cocktail-install uninstall` |

如非默认位置，每次操作均须传入相同的 `--install-dir`。旧命令 `--upgrade` 仍可用。在线模式读取 [官方发布页](https://github.com/CocktailMC/Cocktail/releases)，核对 SHA256SUMS 或 GitHub 资产摘要。两者均存在时必须一致。无匹配制品时请明确选择源码编译。

### 离线安装

下载对应系统和架构的 ZIP 或 tar.gz 以及可信校验清单。以下校验值只适用于 Linux x86_64 的 AT.01+B48。

```sh
./Cocktail-install install --archive ./Cocktail.26Q4.08.AT.01+B48.Linux.x86_64.tar.gz \
  --sha256 0adb7b54e4f648f1cb93819c4ddca54c8cbbe9e07fda7e68a9358bcf94b32ff8
```

### 源码编译安装

需预装当前稳定版 Rust / Cargo、Node.js 22.12+、npm、本机编译工具链及项目依赖。Windows 需 MSVC Build Tools 与 Windows SDK。在线源码另需 Git。仅编译可信代码，Cargo 和 npm 会运行构建脚本。请让安装目录与源码目录分开。

默认编译最新公开标签。后台执行 cargo build --locked --release，构建控制面、运行时、init 和 agent。前端复制到隔离临时目录执行 npm ci 与 npm run build，保留原有 node_modules。编译需要网络或已有依赖缓存、足够磁盘和时间。可通过 CARGO_TARGET_DIR 指定绝对缓存路径。doctor 仅检查命令路径，不自动修改系统工具链。

## 数据与恢复

| 平台 | 默认目录 | 手动启动 |
|---|---|---|
| Windows | `%LOCALAPPDATA%\Cocktail` | `app\Start-Cocktail.cmd` |
| Linux | `~/.local/opt/cocktail` | `app/start-cocktail.sh` |

安装器沿用 Python 版的便携布局，程序放在 app，业务数据默认在同级 data。可设置 COCKTAIL_BIND 和 COCKTAIL_DATA_DIR。首次启动建议仅监听回环地址。不要把数据、密钥或安装器放进 app。不会注册系统服务，也不修改防火墙。

升级、回滚、卸载前请停掉控制面和运行时，备份数据、密钥和外部数据库。安装器只管理同平台且有有效标记的 app。升级和回滚会保留原程序到 app-backup-时间戳。程序回滚不恢复数据库，如涉及数据格式变化请同时恢复匹配的离线备份。

卸载只移除当前 app 中与安装清单匹配的原始文件。用户新增或修改的文件、没有逐文件清单的旧程序会保留到 app-residual-时间戳。data、外部数据库和历史程序备份均保留。中断后先核对程序、备份及 .cocktail-install.lock，确认没有安装进程后再处理残留锁。

## 构建安装器

在本目录使用 Go 1.26+。Windows PowerShell 可执行 `.\build.ps1` 测试并生成两个 x86_64 程序与 SHA256SUMS。

```sh
go test ./...
go vet ./...
CGO_ENABLED=0 GOOS=linux GOARCH=amd64 go build -buildvcs=false -trimpath -ldflags="-s -w" -o dist/Cocktail-install .
CGO_ENABLED=0 GOOS=windows GOARCH=amd64 go build -buildvcs=false -trimpath -ldflags="-s -w" -o dist/Cocktail-install.exe .
```
