# Cocktail-install

Windows 和 Linux 终端安装器支持 x86_64 与 AArch64。预编译包和离线包安装无需 Python、Go、Rust 或 Node.js。

## Linux 一键安装

[复制一键命令](../README.md#linux-一键安装)。[预发布页](https://github.com/CocktailMC/Cocktail/releases/tag/v26Q4.10.DT.01-arm64) 的 `tui.sh` 对应本目录的 `install.sh`。默认打开 Go 安装器的交互菜单。请在终端中执行，保留标准输入供菜单读取按键。上下键选择操作，Enter 确认，Esc 返回，Q 退出。打开主菜单不会自动安装或启动服务。发布页原来的 `install.sh` 仍用于旧版自动安装命令。

脚本从 `v4.gh-proxy.org` 下载。文件传输失败时，脚本依次尝试 `gh-proxy.com` 和 GitHub 直连。校验失败立即停止。代理可以看到请求地址和客户端 IP。已取得可信源码时，运行 `sh Cocktail-install/install.sh` 可跳过脚本下载。设置 `COCKTAIL_GH_PROXY=0` 可让该本地脚本仅用 GitHub 直连。

- 自定义安装目录可先运行 `export COCKTAIL_INSTALL_DIR="$HOME/Cocktail-test"`，请使用绝对路径。也可在主菜单选择“更改安装目录”。
- 向导中选择“预编译安装”需要直连 GitHub API。ARM64 测试安装器对应 `v26Q4.10.DT.01-arm64`，x86_64 的 r4 对应 `v26Q4.09.BT-D.02`。无法查询版本时可以选择“本地离线安装”，输入对应的 tar.gz 路径和 SHA-256。
- 需要跳过向导时，将命令最后的 `sh "$f"` 改成 `sh "$f" --auto`（安装并前台启动）或 `sh "$f" --no-start`（只安装）。两种方式均通过代理下载对应的固定版本，校验后交给 Go 安装器离线安装，已有 `app` 时停止。

## Linux ARM64 原生 Go 安装器

可以直接下载 [ARM64 安装器](https://v4.gh-proxy.org/https://github.com/CocktailMC/Cocktail/releases/download/v26Q4.10.DT.01-arm64/Cocktail.install.Linux.aarch64)。通过[预发布页](https://github.com/CocktailMC/Cocktail/releases/tag/v26Q4.10.DT.01-arm64)核对摘要后运行以下命令。若已用一键命令安装，请保持相同安装目录。

```sh
chmod 700 ./Cocktail.install.Linux.aarch64
./Cocktail.install.Linux.aarch64 --tui --install-dir "$HOME/Cocktail-arm64-preview"
```

选择“安装 Cocktail” → “预编译安装” → “最新版本”。Go 安装器按本机平台匹配 `.Linux.aarch64.tar.gz`，无需手选架构或指定本地归档。用 `install --dry-run` 可预览文件名和摘要。此测试版仅适用于同一测试密钥签名的应用包，指定标签时请使用 `v26Q4.10.DT.01-arm64`。

开发分支中的新选包逻辑会从最近 100 个发布中筛选支持当前系统和架构的版本，再按发布时间排序。手动指定的标签不会被替换。已发布的测试安装器先选最新版本再匹配架构。

## 手动下载

按[平台对照表](../README.md#快速开始)选择同一发布的安装器、应用包和 `SHA256SUMS`。使用 `Get-FileHash -Algorithm SHA256` 或 `sha256sum` 对照可信摘要，再将安装器重命名为 `Cocktail-install.exe` 或 `Cocktail-install`。安装器签名和应用清单签名必须使用相同密钥。详见[签名与部署](../docs/signing.md)。

自动下载脚本 `get.ps1` 和 `get.sh` 读取 `COCKTAIL_RELEASE_TAG` 及 `COCKTAIL_INSTALLER_SHA256`，按本机架构下载并校验安装器。请使用所选版本对应的安装器摘要。下方命令以手动下载并重命名后的文件为例。

## 下载加速

本分支的引导脚本、Python 安装器和新构建的 Go 安装器优先使用 `https://v4.gh-proxy.org/`，传输失败时依次尝试 `https://gh-proxy.com/` 和 GitHub 直连。已发布的 ARM64 测试安装器和 r4 仍沿用原在线下载逻辑。代理服务能看到请求的文件地址和客户端 IP。SHA-256 或签名不匹配时停止安装。版本列表和发布摘要通过 GitHub API 直连。没有独立的 GitHub 文件摘要时，校验清单也走直连。源码引导脚本、第三方依赖和本地归档不经过此代理。

[仓库根目录的下载命令](../README.md#下载加速)会自动识别架构并验证安装器。在本目录运行时，Windows 使用 `.\get.ps1 --tui`，Linux 使用 `sh ./get.sh --tui`，都需要先设置上面的两个环境变量。首次启动后选择在线预编译包，安装器仍会优先使用代理。

### 手动下载应用包

在同一版的发布说明中找到本机平台和架构，点击“V4 加速”，或复制原始 GitHub Release 文件地址，保留完整的版本号、构建号和文件名。以下命令只保存文件，不执行安装。

```powershell
$url = Read-Host 'GitHub Release 文件直链'
if (-not $url.StartsWith('https://github.com/CocktailMC/Cocktail/releases/download/')) { throw '请使用官方文件直链' }
$file = [Uri]::UnescapeDataString(([Uri]$url).Segments[-1])
if ($file -notmatch '^Cocktail\.[a-zA-Z0-9.+_-]+$' -or (Test-Path -LiteralPath $file)) { throw '请检查文件名或已有文件' }
Invoke-WebRequest -UseBasicParsing -Uri "https://v4.gh-proxy.org/$url" -OutFile $file
Get-FileHash -LiteralPath $file -Algorithm SHA256
```

```sh
printf 'GitHub Release 文件直链 > '; read -r url
case "$url" in
  https://github.com/CocktailMC/Cocktail/releases/download/*/Cocktail.*.Linux.*.tar.gz)
    (set -C; curl --proto '=https' --proto-redir '=https' -fsSL "https://v4.gh-proxy.org/$url" > cocktail-download.tar.gz &&
      sha256sum cocktail-download.tar.gz) ;;
  *) echo '请使用官方 Linux tar.gz 文件直链' >&2 ;;
esac
```

以上 Linux 示例用于 tar.gz 便携包。将显示的摘要与该版可信清单逐字核对，匹配后按[离线安装](#离线安装)操作。校验失败时删除本次下载的文件，切勿运行。

### 切换到直连

在运行安装器或下载脚本前设置以下环境变量。删除变量后恢复默认设置。

```powershell
$env:COCKTAIL_GH_PROXY = '0'
```

```sh
export COCKTAIL_GH_PROXY=0
```

无法访问 GitHub API 时，可以将浏览器中的公开 Release 文件链接加上 `https://v4.gh-proxy.org/` 前缀下载。请通过独立可信渠道核对安装器和应用包的 SHA-256，再按[离线安装](#离线安装)操作。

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

未指定目录时 Windows 使用 `%LOCALAPPDATA%\Cocktail`。遇到写入错误可在向导中改用固定的可写目录，避免在临时下载目录保存数据。

从源码运行 `build.ps1` 还会生成 `Cocktail-portable.cmd`，双击可管理脚本旁的 `Cocktail-portable`。清理构建目录前请先移走整个便携目录。

用 ↑ ↓ 或 J K 选择，Enter 确定，Esc 返回。数字键 1–9 定位菜单项，版本列表支持 PgUp / PgDn。安装确认页按空格切换完成后启动。已开始切换目录时会先完成切换或恢复。

1. **更改安装目录**可切换管理位置。首次使用建议保留默认目录。
2. **安装 Cocktail** 提供在线预编译包和本地离线包两种方式。
3. 在线安装可选最新版本、正式版、历史版本或手动标签。列表显示发布日期、预发布状态及本机是否有预编译包。
4. 核对路径、来源、版本和校验值。完成后可立即启动，打开 <http://127.0.0.1:11011> 初始化管理员和数据库。
5. 已安装时，可查看详情、启动服务、升级、回滚或卸载。回滚和卸载的默认选项均为取消。

## 命令行

下列命令使用 Linux 文件名。Windows 请替换为 `.\Cocktail-install.exe`。写入操作默认询问，自动化时传 `--yes`。使用 `--dry-run` 检查计划，不下载安装包、不编译、不改动安装位置。运行 `--help` 查看选项。

| 操作 | 命令 |
|---|---|
| 最新公开版本，含预发布 | `./Cocktail-install install --start` |
| 列出最近 100 个发布记录 | `./Cocktail-install list` |
| 仅最新正式版 | `./Cocktail-install install --stable` |
| 指定预编译包 | `./Cocktail-install install --mode download --version <tag> --yes` |
| 检查编译工具路径 | `./Cocktail-install doctor` |
| 查看当前版本及备份 | `./Cocktail-install status` |
| 前台运行 | `./Cocktail-install start` |
| 升级到指定版本 | `./Cocktail-install upgrade --version <tag>` |
| 回滚到最近程序备份 | `./Cocktail-install rollback` |
| 选择程序备份 | `./Cocktail-install rollback --backup <status中列出的目录名>` |
| 卸载当前程序 | `./Cocktail-install uninstall` |

如非默认位置，每次操作均须传入相同的 `--install-dir`。旧命令 `--upgrade` 仍可用。在线模式读取 [官方发布页](https://github.com/CocktailMC/Cocktail/releases)，核对 SHA256SUMS 或 GitHub 资产摘要。两者均存在时必须一致。无匹配制品时请选择其他已签名版本或本地签名包。

### 离线安装

使用本机平台对应的已签名 ZIP 或 tar.gz。将下方两个变量替换成实际文件路径和发布方提供的应用包校验值。

```sh
./Cocktail-install install --archive "$ARCHIVE" --sha256 "$SHA256"
```

### 源码编译安装

当前安装器不直接部署源码。请先在可信发布机[编译并签名](../docs/signing.md)，再用 `--archive` 和 `--sha256` 安装。

## 网络与服务

主菜单按 `S`。在“监听地址”中填写 IP 和端口，例如 `127.0.0.1:11011`、`192.168.1.20:18080` 或 `[::1]:11011`。端口为 1–65535。选择“后台启动”即可关闭终端，后续可在同一菜单停止或重启。安装后默认不注册服务。

命令行示例中每次操作都指向同一个安装根目录。Windows 将 `./Cocktail-install` 替换为 `.\Cocktail-install.exe`。写入和启停操作默认要求确认，自动化可追加 `--yes`。Linux 若沿用默认目录，请删去示例中所有的 `--install-dir ./Cocktail-portable`。

```sh
./Cocktail-install network --install-dir ./Cocktail-portable --bind 127.0.0.1:18080
./Cocktail-install background --install-dir ./Cocktail-portable
./Cocktail-install status --install-dir ./Cocktail-portable
./Cocktail-install restart --install-dir ./Cocktail-portable
./Cocktail-install stop --install-dir ./Cocktail-portable
```

- `network` 不带 `--bind` 时查看配置。设置保存在安装根目录的 `cocktail.bind`，升级和程序回滚时保留，下次启动生效。启动进程环境中的 `COCKTAIL_BIND` 优先，系统服务通常不继承终端环境变量。旧版启动脚本请通过升级更新，也可直接使用新版安装器启动。
- 监听设置作用于管理面板和 API。默认端口 11011，`0.0.0.0` 表示监听所有 IPv4 接口。HTTP 明文传输，建议仅监听回环地址，远程访问使用 SSH 隧道或 HTTPS 反向代理。安装器不修改防火墙、路由器端口映射或下载代理。
- 后台输出追加到安装根目录的 `cocktail.log`。状态表示管理进程是否运行，应用就绪可访问 `/api/v1/health` 检查。前台启动通过 Ctrl+C 停止。

### 自动启动

先停止正在运行的控制面，选择“注册自动服务”并确认，或执行 `./Cocktail-install service-install --install-dir ./Cocktail-portable`。注册后用“后台启动”立即启动，后台启停命令会自动转到系统服务。

- **Windows** 使用管理员终端注册、管理和移除 Windows 自动服务。服务通过 SCM 在开机时启动，使用 `NT AUTHORITY\LocalService`。确保此账户能进入安装目录、读取执行 app，并写入运行锁、日志和数据。请使用受信任的固定目录，不要授予普通用户对服务程序的写权限。安装器不会自动修改 ACL。
- **Linux** 注册为当前用户的 systemd 服务，写入用户配置目录下的 `systemd/user/`，登录时自启。需要可用的 `systemctl --user`。若需开机即启动且退出登录后继续运行，可由管理员为该账户启用 `loginctl enable-linger 用户名`。该设置影响整个用户账户，安装器不会自动更改。
- 服务名根据安装路径生成，见 `status`。迁移或卸载前先执行 `stop` 和 `service-remove`，均传相同的 `--install-dir`。移除服务保留程序、数据、监听配置与日志。升级或回滚先停服，回滚到没有服务宿主的旧版前需移除服务。

### 常见问题

| 现象 | 处理办法 |
|---|---|
| 找不到原安装或显示“尚未安装” | 对照原来的目录运行 `status --install-dir <安装根目录>`。不要指向其中的 `app` 或 `data`。 |
| 地址已保存但仍使用旧端口 | 检查 `network` 的输出和服务环境中的 `COCKTAIL_BIND`。前台进程按 Ctrl+C 停止后重新启动，后台进程用 `restart`。 |
| 后台启动后页面打不开 | 查看安装根目录的 `cocktail.log`，确认端口未被占用、IP 属于本机。浏览器访问具体 IP，不能把通配监听地址当作远程主机地址。 |
| Windows 服务拒绝访问 | 确认管理终端已提升权限，并核对服务账户对程序、配置、数据和日志目录的权限。仅需关闭终端后继续运行时，可直接使用普通后台模式。 |
| Linux 提示无法连接用户总线 | 在安装用户的正常登录会话执行 `systemctl --user status` 检查用户管理器，或选择无需注册服务的后台模式。 |

## 数据与恢复

| 平台 | 默认目录 | 手动启动 |
|---|---|---|
| Windows | `%LOCALAPPDATA%\Cocktail` | `app\Start-Cocktail.cmd` |
| Linux | `~/.local/opt/cocktail` | `app/start-cocktail.sh` |

安装器沿用 Python 版的便携布局，程序放在 app，业务数据默认在同级 data。可设置 COCKTAIL_BIND 和 COCKTAIL_DATA_DIR。首次启动建议仅监听回环地址。不要把数据、密钥或安装器放进 app。仅在手动选择后注册服务，不修改防火墙。

升级、回滚、卸载前请停掉控制面和运行时，备份数据、密钥和外部数据库。安装器只管理同平台且有有效标记的 app。升级和回滚会保留原程序到 app-backup-时间戳。程序回滚不恢复数据库，如涉及数据格式变化请同时恢复匹配的离线备份。

卸载只移除当前 app 中与安装清单匹配的原始文件。用户新增或修改的文件、没有逐文件清单的旧程序会保留到 app-residual-时间戳。data、外部数据库和历史程序备份均保留。中断后先核对程序、备份及 .cocktail-install.lock，确认没有安装进程后再处理残留锁。

## 构建安装器

在本目录使用 Go 1.26+。Windows PowerShell 可执行 `.\build.ps1` 测试并生成 Windows 和 Linux 的 x86_64、AArch64 四个程序及 SHA256SUMS。请先按[构建与密钥](../docs/signing.md#构建与密钥)配置签名环境。

```sh
go test ./...
go vet ./...
CGO_ENABLED=0 GOOS=linux GOARCH=amd64 go build -buildvcs=false -trimpath -ldflags="-s -w -X main.signingPublicKey=$COCKTAIL_SIGNING_PUBLIC_KEY" -o dist/Cocktail-install .
node ../scripts/sign-components.mjs installer dist/Cocktail-install
CGO_ENABLED=0 GOOS=windows GOARCH=amd64 go build -buildvcs=false -trimpath -ldflags="-s -w -X main.signingPublicKey=$COCKTAIL_SIGNING_PUBLIC_KEY" -o dist/Cocktail-install.exe .
node ../scripts/sign-components.mjs installer dist/Cocktail-install.exe
```
