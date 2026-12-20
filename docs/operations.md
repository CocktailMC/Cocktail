# Cocktail 运维手册

首次安装可直接使用[跨平台安装器](../README.md#快速开始)。本手册记录服务的启动方式、需要备份的数据和故障恢复步骤。文中 `data/` 表示实际数据根目录。设置了 `COCKTAIL_DATA_DIR` 时请替换成配置值。

## 1. 平台与产物

| 平台 | 产物 | 运行时形态 |
|---|---|---|
| Windows / Linux 的 x86_64 和 AArch64 | 签名安装器管理的便携安装 | 前台、普通后台、Windows SCM 自动服务或 Linux systemd 用户服务 |
| Linux x86_64 / AArch64 | `.deb` / `.rpm` | detached：`cocktail-runtime.service` 常驻，`cocktail-control.service` 提供 API |
| Windows | zip 便携包；MSI（可选产物） | embedded：control 以子进程方式拉起 `cocktail-init` |
| 容器 | 无官方镜像（实例可用 Docker/Podman 运行，控制面本身不提供镜像） | — |

- 打包入口：Linux `python3 scripts/package_linux.py`（deb/rpm，缺 `nfpm` 自动下载）；Windows `scripts/package-windows.ps1`（zip）、`scripts/package-windows-msi.ps1` + `packaging/windows/Cocktail.wxs`（WiX v3，CI 视为 optional）。
- Linux 安装包 payload 至少包含 `cocktail-control`、`cocktail-init`、`cocktail-runtime`、`cocktail-agent` 四个二进制与管理端静态站点（`install-smoke.yml` 断言）。
- 用 `GET /api/v1/health` 的 `version` 和 `release` 核对运行版本。下载前在[发布页](https://github.com/CocktailMC/Cocktail/releases)核对标签、系统和架构。

### 下载与网络排查

使用 [Gitee 国内入口](../README.md#linux-一键安装) 打开 Go 向导。脚本优先下载 Gitee 发行附件，附件缺失或连接失败时尝试 GH-Proxy，最后尝试 GitHub 直连。若环境要求只直连，启动本地下载脚本前设置 `COCKTAIL_GH_PROXY=0`。若版本查询失败，请检查 `api.github.com` 的连通性，或从同一发布的“下载”表选择镜像链接，在可信渠道核对摘要后[离线安装](../Cocktail-install/README.md#离线安装)。不要把带令牌或签名查询参数的私有链接交给代理。维护者见 [Gitee 同步说明](../scripts/release/README.md#gitee-同步)。

### 便携安装的服务管理

通过[代理下载命令](../README.md#下载加速)安装后，在同一目录重新打开向导，按 `S`。安装根目录下的 `app/` 存放程序，`cocktail.bind` 保存监听地址，`cocktail.log` 记录后台输出。以下命令均传入原来的 `--install-dir`，或在默认目录下省略该参数。

| 操作 | 安装器子命令 | 生效方式 |
|---|---|---|
| 查看地址与状态 | `network`、`status` | 运行状态指管理进程，应用就绪请另查健康接口 |
| 更改监听地址 | `network --bind 127.0.0.1:18080` | 重启后使用，进程环境变量优先 |
| 普通后台运行 | `background`、`restart`、`stop` | 未注册服务时由安装器管理，日志追加到安装根目录 |
| 注册服务 | `service-install` | 先停止控制面，注册后用 `background` 立即启动 |
| 取消自启并移除服务 | `stop` 后执行 `service-remove` | 保留程序、配置和数据，迁移和卸载前执行 |

Windows 使用管理员权限管理 SCM 服务，运行账户为 `LocalService`。Linux 使用当前账户的 `systemctl --user`，默认登录自启。需在无人登录时启动请参阅[自动启动](../Cocktail-install/README.md#自动启动)。服务名由安装目录生成，可在注册后用 `status` 查询。以下第 2 节的系统级 unit 和环境文件适用于 deb/rpm。

## 2. Linux 安装与 systemd

### 2.1 安装

```bash
# Debian / Ubuntu
sudo apt install ./cocktail_<version>_amd64.deb

# RHEL / Fedora / openEuler
sudo dnf install ./cocktail-<version>.x86_64.rpm
```

安装包会：

1. 安装三个二进制到 PATH：`/usr/bin/cocktail-control`、`/usr/bin/cocktail-init`、`/usr/bin/cocktail-runtime`（`install-smoke.yml` 断言）。
2. 安装管理端静态文件（`/usr/share/cocktail/web/index.html`，`install-smoke.yml` 断言实际布局）。
3. 安装环境变量文件 `/etc/cocktail/cocktail.env`。
4. 安装并启用两个 systemd 服务：

```ini
cocktail-runtime.service   # detached manager（Unix socket），可独立于 control 运行
cocktail-control.service   # 控制面 HTTP + WS，默认 127.0.0.1:11011
```

### 2.2 常用命令

```bash
sudo systemctl status cocktail-control cocktail-runtime
sudo systemctl restart cocktail-control
sudo systemctl restart cocktail-runtime   # 会使由它监督的实例进入重连/接管流程

# 停止自动拉起 runtime（停止后不会被 control 自动重拉）
cocktail-control stop-runtime
```

- 两个服务的工作目录都是 `/var/lib/cocktail`。未设置 `COCKTAIL_DATA_DIR` 时，相对路径 `data/` 对应 `/var/lib/cocktail/data/`。
- 环境变量文件 `/etc/cocktail/cocktail.env` 由 systemd `EnvironmentFile=` 加载；修改后需 `systemctl restart` 才生效。
- 如使用 systemd 覆盖配置，可执行 `systemctl show cocktail-control cocktail-runtime -p WorkingDirectory -p User` 核对实际工作目录和账号。

#### 升级独立 Runtime

Control 在接入和重连时通过 `runtime.info` 核对 RPC 协议号、完整构建版本（含构建号）、进程 ID 和数据目录。内嵌的 cocktail-init 也执行相同检查。握手失败时，Control 断开该连接，不从该进程读取主密钥，不自动关闭旧 Runtime 或另起内嵌进程。首次连接失败会阻止启动，重连失败时相关 RPC 暂不可用。

1. 升级前在原控制面暂停调度，确认备份、恢复和安装任务完成，正常保存并停止实例。若新 Control 已因版本不匹配退出，请使用与旧 Runtime 配套的原控制面完成维护。跨数据库版本回退前先核对备份和迁移状态。
2. 停止 Control。由 systemd 托管的 Runtime 使用对应服务单元停止。由 Control 拉起的独立 Runtime 在相同运行账号、工作目录和数据目录下使用 `cocktail-control stop-runtime`。确认目标进程已退出，切勿删除活动 socket 或强杀进程。
3. 备份数据和配置，从同一构建包替换控制面、Runtime、init 及 web。独立服务按 Runtime、Control 顺序启动，自动拉起模式只启动 Control。检查日志中的 runtime_version、runtime_pid 和控制面 version，核对实例、备份及任务后恢复调度。

### 2.3 首次启动

1. 首次启动前限制管理端口的访问范围。在 `/etc/cocktail/cocktail.env` 设置 `COCKTAIL_BIND=127.0.0.1:11011`，重启控制面。
2. 通过本机浏览器或 SSH 端口转发访问 <http://127.0.0.1:11011>，完成[数据库与管理员初始化](#首次部署数据库与主备切换)。
3. 需要远程管理时，启用 HTTPS 反代和 WebSocket 转发，并按[安全手册](security.md)配置会话 Cookie。

## 3. Windows 安装

使用 Cocktail-install 时，按上面的[便携安装说明](#便携安装的服务管理)操作。以下说明适用于直接解压 ZIP 或使用 MSI 的场景。

### 3.1 zip 便携包

- 从解压目录启动，数据默认位于工作目录的 `data\`。首次运行前可在 PowerShell 中设置 `$env:COCKTAIL_BIND = '127.0.0.1:11011'`。
- 运行 `cocktail-control.exe`；Windows 上运行时为 embedded（`cocktail-init` 子进程）。
- 普通运行建议使用非管理员账户。全局防火墙/netops 功能需要管理员权限（IPv4 `SetTcpEntry` 即时踢连接；IPv6 仅能靠防火墙规则）。

### 3.2 MSI（可选）

- 由 `scripts/package-windows-msi.ps1` + WiX v3 生成；CI 中为 optional 产物。
- 安装路径、服务注册方式与实际文件名**未验证**；正式部署前请以 `packaging/windows/Cocktail.wxs` 为准。

### 3.3 便携模式注意事项

- 关闭浏览器或退出安装向导不会停止后台服务。Windows 控制面进程退出时会停止其托管的 `cocktail-init`。后台运行和控制面退出后继续托管实例是两种不同需求。
- 从 zip 迁移到另一台机器：整目录复制（含 `data\`）即可；密钥 `data\master.key` 必须一起迁移，否则已加密凭据无法解密。

## 4. 数据目录与迁移

主存储支持 PostgreSQL、SQLite 和 MySQL。已有 SQLite 安装继续使用 `data/cocktail.db`；旧版 `state.json` 内的计划任务会在首次升级时迁移到数据库，与实例快照共同提交。SQLite 继续生成原子写入的兼容快照。完整数据目录包括：

```text
data/
  cocktail.db            # SQLite 主存储（选择 SQLite 时）
  database.json          # 外部数据库加密连接配置
  .database.key          # 外部数据库配置加密密钥，与 database.json 一起备份
  database-writer.json   # 主备切换后选中的写库，重启时优先沿用
  state.json             # SQLite 兼容快照、旧版计划任务迁移来源
  master.key             # 加密主密钥（迁移必须带上）
  master.salt            # 仅 passphrase 模式存在
  audit.jsonl            # 审计兼容追加文件（主查询在数据库 audit_log）
  .plugin-token          # 插件机器 Token（Unix 0600）
  instances/<id>/        # 实例工作目录（JRE、服务端文件、.cocktail/tmp）
  backups/<instance_id>/ # 备份 zip
  exports/               # 世界导出（与备份隔离）
  units/<safe_id>/       # 通用 Unit 默认 workdir
  logs/                  # <id>.console.log、runtime.log、services/
  plugins/ extensions/   # 插件与扩展
  runtime/7z/            # 7z 运行时缓存
  runtime.sock           # XDG_RUNTIME_DIR 不可用时的 detached socket
  runtime.disabled       # stop-runtime 标记，阻止自动重拉
```

### 迁移到另一台主机

先按第 9 节创建一致的备份。目标机应安装相同版本，并使用与原机一致的工作目录路径。检查两个服务的 `COCKTAIL_DATA_DIR` 和实例的绝对路径，确认运行账号有读写权限，再启动目标机。迁移期间保持原控制面停机，避免两个调度器同时执行计划任务。

旧版部署可能把实例放在自定义目录，却仍将数据库、状态和密钥写入原工作目录的 `data/`。迁移前对照两处内容，分别留存原件。若原有面板出现首次部署向导，先停止服务，检查是否指向了空目录。

### 首次部署数据库与主备切换

启动 Cocktail 后，首次部署向导会要求选择 PostgreSQL（推荐）、SQLite 或 MySQL。SQLite 自动创建本地 `data/cocktail.db`。PostgreSQL / MySQL 使用现有的专用空数据库和具有建表、建索引、读写数据权限的账号，例如：

```text
postgresql://cocktail:<password>@db-primary:5432/cocktail?sslmode=verify-full
mysql://cocktail:<password>@db-primary:3306/cocktail?ssl-mode=verify_identity
```

将示例中的用户名、密码、主机和库名替换为实际值。密码中的 `@`、`/`、`#` 等保留字符需要百分号编码。上面的 TLS 示例要求客户端信任证书链且主机名匹配证书。

1. 如需主备，请先在数据库侧配置复制、故障晋升和旧主库隔离。两端使用不同主机或端口，库名相同。向导要求主库可写、备库只读。
2. 选择“检测并继续”确认连接角色。点击“安装并进入”后，控制面在主库创建表并写入集群标识，配置备库时还会等待标识复制。若提示同步失败，先检查复制延迟、目标库名和备库查询权限。
3. 初始化后查看健康接口。外部库部署的 `database.json` 和 `.database.key` 必须配套保存。已配置外部库但尚未创建管理员时，重新打开向导可继续使用当前库。
4. 已初始化的 SQLite 部署升级时会沿用原文件。跨引擎迁移需要单独导出、转换和校验数据。首次部署向导只负责初始化。

#### 验证故障切换

在隔离环境中先创建一条可核对的记录，再通过数据库集群管理工具执行受控切换。切换期间持续检查健康接口。

```bash
curl -fsS http://127.0.0.1:11011/api/v1/health
```

| 字段 | 如何判断 |
|---|---|
| `status` | `ok` 表示面板与管理员状态可读。数据库读取失败时可能返回 HTTP 200 和 `degraded`，监控应解析响应体。 |
| `database_kind` | `postgresql`、`mysql` 或 `sqlite`。 |
| `database_redundant` | `true` 表示配置了备库地址。复制延迟和备库健康需在数据库侧监控。 |
| `database_endpoint` | `primary` / `standby` 对应向导里的两个地址，`local` 表示 SQLite。晋升后显示 `standby` 表示当前写入配置的第二个地址。 |

确认新主库可写后，核对原记录，再保存并重新读取一项测试修改。连接池在分配连接时校验集群身份与可写状态，切换后将地址选择记录到 `database-writer.json`。旧主库恢复时，控制面会继续使用当前可写节点。

切换期间，已开始的事务可能失败。控制面不会自动重放事务。请求超时后先查询操作结果，确认尚未执行再重试。异步复制可能有数据延迟，集群标识只能证明身份。若两端都不可写，先恢复数据库写入角色，再检查控制面日志。启动阶段无法建立连接池时，恢复数据库后还需重新启动控制面。

## 5. 环境变量全表

Linux deb/rpm 系统服务读取 `/etc/cocktail/cocktail.env`。其他部署方式请检查实际启动进程的环境。下表列出直接运行控制面的代码默认值。Cocktail-install r3 启动时依次使用进程的 `COCKTAIL_BIND`、安装根目录的 `cocktail.bind`、`127.0.0.1:11011`。

| 变量 | 默认 | 作用 |
|---|---|---|
| `COCKTAIL_BIND` | `127.0.0.1:11011` | 省略或留空时仅监听本机。无效地址阻止启动。显式配置的非回环地址仍会生效并记录告警 |
| `COCKTAIL_API_TOKEN` | 空（不启用） | owner 级机器 Token：等同超管、跳过 CSRF。仅用于可信自动化 |
| `COCKTAIL_WEBHOOK_URL` | 空 | 全局崩溃 Webhook（面板设置可覆盖）；单次 POST，无重试队列 |
| `COCKTAIL_WEB_ROOT` | 无；回退 `./web`→`admin/dist`→exe 同目录 | 管理端静态目录 |
| `COCKTAIL_CORS_ORIGINS` | 追加本机 `5173`/`11011` 四个来源 | 额外 CORS 来源（逗号分隔） |
| `COCKTAIL_PROXY` | 无；Windows 读系统代理 | 强制 HTTP 代理（下载 JRE/插件/更新） |
| `HTTPS_PROXY` / `HTTP_PROXY` | 系统环境 | reqwest 标准代理变量（标准库行为） |
| `ALL_PROXY` / `all_proxy` | 系统环境 | 代理自动检测（与 `HTTPS_PROXY`/`HTTP_PROXY` 同组，`http.rs::env_proxy_set`） |
| `WSL_DISTRO_NAME` / `WSL_INTEROP` | 系统环境（WSL 自动设置） | 平台探测标记 WSL（`platform.rs`），无需手动配置 |
| `COCKTAIL_MASTER_KEY` | 无 → `data/master.key` → 随机生成 | 主密钥：32 字节 hex 或 passphrase |
| `COCKTAIL_DATA_DIR` | `data` | 数据根目录、实例目录根、运行时隔离键 |
| `COCKTAIL_INIT_PATH` | exe 同目录 / PATH | `cocktail-init` 二进制路径 |
| `COCKTAIL_PLANE` | `http://127.0.0.1:11011` | Agent 连接主控的基地址 |
| `COCKTAIL_NODE_TOKEN` | 必填（Agent） | 节点 Token；缺失时 Agent 无法接入 |
| `COCKTAIL_PLUGIN_HOST` | `wasm://in-process` | 插件宿主地址（可指向 .NET 宿主） |
| `COCKTAIL_PLUGIN_TOKEN` | 生成 `data/.plugin-token` | 插件机器 Token（受限 `plugin` 角色 + 路径白名单） |
| `COCKTAIL_PLUGIN_DIR` | `data/plugins` | 插件目录 |
| `COCKTAIL_PLUGIN_AUTOSTART` | `1` | 是否自启动插件宿主 |
| `COCKTAIL_PLUGIN_EVENTS` | 空（仅状态类事件） | `all` / `1` 时转发日志/指标/下载事件 |
| `COCKTAIL_COOKIE_SECURE` | 空 | 给会话 Cookie 追加 `Secure`（HTTPS 部署必须开） |
| `COCKTAIL_JOBS` | 开启 | `0`/`false`/`off`/`no` 关闭 Job 记录，回退直执行 |
| `COCKTAIL_JOB_TIMEOUT_SECS` | `1800` | 单 Job 执行预算（秒），超时收敛为 `timed_out` |
| `COCKTAIL_RUNTIME_SOCKET` | `$XDG_RUNTIME_DIR/cocktail/runtime-<deployment>.sock` → `data/runtime.sock` | detached manager socket 路径 |
| `COCKTAIL_RUNTIME_PATH` | exe 同目录 / PATH / `cocktail-init` | `cocktail-runtime` 二进制路径 |
| `COCKTAIL_RUNTIME_EMBEDDED` | 未设（Unix 默认 detached） | `1` 强制 embedded |
| `COCKTAIL_RUNTIME_DISABLED` | 未设 | `1` 禁用 detached（Unix） |
| `COCKTAIL_TUTORIALS` | 内置目录 | 教程目录 JSON 文件路径 |
| `XDG_RUNTIME_DIR` | 无 → `data/runtime.sock` | detached socket 目录 |
| `DOCKER_HOST` | 系统默认 | 容器引擎地址 |
| `PATH` | 系统 | 查找 `cocktail-init`/`cocktail-runtime`/`java` |
| `HOSTNAME` | 空 | Agent 节点名回退值 |
| `COCKTAIL_LOG_FORMAT` | 文本 | 设为 `json` 输出逐行 JSON，关闭动态行。重定向 stderr 或 TERM=dumb 也会关闭动画。 |
| `RUST_LOG` | 无 | tracing 过滤（如 `info`、`cocktail_control=debug`） |

注意：

- `COCKTAIL_API_TOKEN` 与 `COCKTAIL_PLUGIN_TOKEN` 语义完全不同（owner vs 受限 plugin），泄漏影响差别巨大，见 [安全文档](./security.md)。
- 修改 `COCKTAIL_BIND`、Cookie、CORS、代理类变量后必须重启 control。

## 6. 端口与防火墙

| 端口 | 用途 | 说明 |
|---|---|---|
| 11011/tcp | 控制面 HTTP + WS | 默认监听 `127.0.0.1`。HTTP 为明文，对外访问建议使用 TLS 反向代理。升级不会自动改写原有环境文件，需核对实际监听地址 |
| 各实例端口 | Minecraft 游戏端口 | 由实例 `server.properties`/创建参数决定 |
| Unit `port` | 通用服务端口 | 启动前会做端口占用预检与 TCP readiness 探针 |
| 容器端口 | `container_port` → 宿主 `port` | 需要 Docker/Podman 可用 |

- Windows：全局网络功能（即时踢连接、防火墙规则）需管理员；IPv6 连接无法即时踢，只能下防火墙规则。
- Linux：实例端口放行用 `ufw`/`firewalld`；netops 规则只管理面板登记过的端口（以 `/netops` 实现为准）。
- 反向代理示例（Nginx）：只代理 `11011` 并启用 `Upgrade`/`Connection` 头以支持 WebSocket；TLS 终止后设置 `COCKTAIL_COOKIE_SECURE=1`。

## 7. 代理与离线环境

- 下载 JRE、插件（Modrinth/Hangar/Spiget）、更新资产均走 reqwest；可用 `COCKTAIL_PROXY` 强制代理，或 `HTTPS_PROXY`/`HTTP_PROXY`。
- Windows 未设置 `COCKTAIL_PROXY` 时读取系统代理。
- 离线部署：控制面本身可离线运行；JRE 与插件需预置到 `data/java/`、`data/plugins/`，或在有网环境完成后再迁移 `data/`。
- **未验证**：代理失败时的错误提示是否可读；各下载源超时/重试参数。

## 8. 运行时 socket（Unix）

- 路径优先级：`COCKTAIL_RUNTIME_SOCKET` → `$XDG_RUNTIME_DIR/cocktail/runtime-<deployment>.sock` → `data/runtime.sock`。
- control 发现 socket 不存在时会自动拉起 `cocktail-runtime --serve <socket>`；断线后 3s 重连。
- 点击"停止 runtime"会在数据目录写 `runtime.disabled` 标记，阻止自动重拉；删除该文件并重启 control 可恢复。
- **未验证**：socket 文件权限、多用户同机隔离。

## 9. 备份与恢复

### 9.1 实例备份（产品功能）

- 创建/删除/恢复/预览：管理端"备份"页，或 `/api/v1/instances/{id}/backups*`。
- 实际落盘：`data/backups/<instance_id>/<timestamp-millis>-<8hex>.zip`（同秒不冲突）；世界导出 / 下载落 `data/exports/<instance_id>/<world>-<stamp>-<rand>.zip`（随机后缀，24h 清理，不进入备份列表）。备份 / 恢复 / 删除 / 预览会拒绝含路径穿越的备份 ID（400 `非法备份名`）。
- 恢复流程：要求实例已停止，并再做一次运行时观测确认无存活进程；先创建**恢复前自动快照**（快照失败则取消恢复；工作目录不存在时跳过并告警；快照不裁剪保留数，可能增加磁盘占用；快照不会覆盖被恢复的那个备份），随后先完整解压到 `.cocktail/tmp` staging → 旧目录改名 `.pre-restore-<ts>` → 原子替换 → 失败回滚；损坏备份失败时原 workdir 保留。该流程的实际验证状态见 [acceptance-report.md](./acceptance-report.md)，未见验收证据前不要当作已保证。
- 限制：仅本地 zip，无 S3/WebDAV；上传/下载当前全量读入内存（body 上限 2 GiB），大文件注意内存峰值；世界重置 API 直接删除目录、无服务端确认（管理端要求输入名称确认），删除前请先备份；世界导入先完整解压再原子替换，损坏 zip 不会先删旧世界。

### 9.2 整机备份与恢复

1. 记录版本、工作目录、数据根目录与外部挂载位置。停止实例和其他写入任务，再停止控制面与运行时。仅停止控制面时，独立运行时可能仍在写文件。
2. 备份完整数据根目录，包含隐藏文件、`master.key`、实例文件和备份。把目录外的实例工作区、服务配置和环境文件一起纳入备份。
3. SQLite 采用停机复制，保留同目录的 WAL 文件。PostgreSQL / MySQL 另用数据库工具制作同一停机窗口的备份，记录恢复点，并保存 `database.json`、`.database.key` 和已有的 `database-writer.json`。
4. 在隔离环境恢复并检查管理员登录、实例列表、计划任务及其下次执行时间。验证外部数据库时使用隔离的数据库副本，避免演练环境接入线上写库。

以下命令适用于使用默认目录的 Linux 系统包。先完成实例停机，再在备份目录执行。归档包含密钥，应限制访问。

```bash
sudo systemctl stop cocktail-control cocktail-runtime
sudo tar -C / -czf "cocktail-$(date +%Y%m%d-%H%M%S).tar.gz" var/lib/cocktail etc/cocktail
```

完成数据库和外部目录备份后，执行 `sudo systemctl start cocktail-runtime cocktail-control`。恢复时先还原数据库、文件和权限，再启动服务。Unix 上检查密钥文件权限和属主。

## 10. 升级与回滚

1. 独立部署先按[升级独立 Runtime](#升级独立-runtime)核对运行中的进程和维护顺序。阅读目标版本的升级说明，记录旧版本并保存对应制品。按第 9 节备份后保持服务停机。
2. 便携版用原安装根目录重新运行安装器，系统版用对应包管理器升级。控制面、运行时和 `web/` 应来自同一版本。
3. 启动服务并核对健康接口、登录、实例状态与计划任务。旧版 SQLite 首次迁移会读取 `state.json` 中的计划任务，后续以数据库为准。
4. 如果升级失败，停止新版服务，恢复同一备份时间点的数据库、数据目录、配置和旧版程序，再启动验证。跨版本表结构的反向兼容性尚未验证。

## 11. 日志与排障

运行时按字节分块读取日志，单行超过 64 KiB 时截断并追加 `[truncated]`。插件宿主的 HTTP 请求响应体上限为 16 MiB，Spiget 图标直连下载上限为 2 MiB。Cocktail-install r3 接受的压缩包最大为 1 GiB，解压时最多 20,000 个条目，累计上限 2 GiB。Python 安装脚本的解压限制为 100,000 个条目和 4 GiB。

| 日志 | 位置 | 用途 |
|---|---|---|
| 便携版控制面 | 后台运行看安装根目录的 `cocktail.log`，前台运行看终端 | 排查端口占用、目录权限与启动错误 |
| deb/rpm 控制面 | systemd journal | `journalctl -u cocktail-control -f` |
| 运行时管理器 | `data/logs/runtime.log` | detached 拉起、churn、重连 |
| supervisor 服务 | `data/logs/services/` | 托管子进程输出 |
| 实例控制台 | `data/logs/<id>.console.log` | 也可在管理端控制台 tab 看 |
| 审计 | SQLite `audit_log`（主）+ `data/audit.jsonl` | 管理端审计页按操作者/动作/实例/关键字过滤 |

### 传输和上游请求排查

下载和解压按传输 ID 推送进度，普通更新间隔约 200 ms，总长度变化、解压阶段切换及结束事件可立即推送。INFO 记录开始、跨过 25%、50%、75% 时的进度采样和完成，失败使用 WARN。未知总长度时不推算百分比。临时启用 `RUST_LOG=cocktail_control=debug,cocktail_init=debug` 可查看详细进度。调试日志可能写入服务日志，排查后恢复原级别。

Arclight 目录请求按完整 URL 缓存成功结果 60 秒。连接、超时、DNS、响应中断及 HTTP 408、502、503、504 最多补试一次，每次 6 秒。TLS、其他 HTTP 错误和格式错误应按分类排查。此策略只用于目录读取，安装和写入操作不会自动重放。

### 11.1 常见故障

| 现象 | 可能原因 | 处理 |
|---|---|---|
| `Runtime handshake rejected` | 独立进程仍是旧构建、目录或协议不匹配 | 核对版本、PID、数据目录和 socket，按[升级独立 Runtime](#升级独立-runtime)维护，不直接强杀 |
| 启动即报 `Address already in use` | 11011 被占用或重复启动 | `netstat -ano \| findstr 11011`（Win）/ `ss -ltnp \| grep 11011`（Linux），停止占用进程或改 `COCKTAIL_BIND` |
| 页面能开但接口 401 | 会话过期（12 天 TTL）或 Cookie 未带上 | 重新登录；确认反代透传 Cookie；HTTPS 下确认 `COCKTAIL_COOKIE_SECURE` 与访问协议一致 |
| 写操作 403 `CSRF` | 缺少 `X-Cocktail-CSRF` 或页面陈旧 | 刷新页面重新登录；脚本调用改用 `COCKTAIL_API_TOKEN` |
| 实例启动提示 EULA | `eula=false` | 管理端实例页接受 EULA（`POST /instances/{id}/eula`），或手工改 `eula.txt` |
| JRE 下载失败 | 无外网/代理未配/镜像不可达 | 配 `COCKTAIL_PROXY` 或预置 `data/java/`；已部署实例检查 `data/instances/<id>/runtime/jre`（meta 与 `java -version` 不符会重建） |
| Docker 不可用 | 引擎尚未启动、当前账号无法连接或 `DOCKER_HOST` 指向错误 | 在运行 init 的账号下检查 `docker version` 的 Server 部分及 `GET /api/v1/docker/status`。首次探测失败后可启动引擎并刷新；修改环境变量后需重启对应进程 |
| 容器 Unit 启动即失败 | `workdir` 用了相对路径被当 bind mount | 改成绝对路径（**未实测**） |
| Windows 网络功能报错 | 未以管理员运行 | 以管理员身份启动；IPv6 踢连接本就缺失 |
| Windows 密钥文件担心可读 | 仅 Unix 设 0600，Windows 无 ACL | 依赖 NTFS 目录权限加固（**未验证**） |
| 面板 503 `db_unavailable` | 连接池繁忙或数据库查询失败 | 保留当前会话。SQLite 检查文件权限、空间和锁，外部库检查网络、可写角色和集群标识。 |
| 节点显示在线但操作无响应 | 心跳无超时、命令丢失 | 重启 agent；注意 agent 重启不会 adopt 运行中实例（已知缺陷） |

## 12. 权限与运行身份

- Windows Docker Desktop：使用 Linux 容器模式。将整套程序解压到正常的应用目录，避免从临时目录运行。若显示 Windows 错误 5，请检查实际运行账号、程序目录的访问策略和 Docker 管道权限。本机测试中从 `.tmp` 运行会失败，即使同一用户的 Docker CLI 可用。无需开放 TCP。容器工作目录挂载到 `/work`，宿主路径须允许 Docker Desktop 访问。详见[实测和复验步骤](acceptance-evidence/btd-docker-windows.md)。
- Linux：服务以 systemd 单元指定用户运行；若需管理 Docker，该用户需在 `docker` 组（安全风险自负）。
- Windows：全局网络功能、防火墙规则、部分端口操作需要管理员；普通权限下仅实例/文件类功能可用。
- 实例目录、`data/` 必须对运行用户可读写；切换运行用户后需修正属主。

## 13. 相关文档

- 架构与组件：[architecture.md](./architecture.md)
- 安全模型与限制：[security.md](./security.md)
- Unit/Job 运维：[units.md](./units.md)
- API 调用：[api.md](./api.md)
- 阶段与冻结：[feature-freeze.md](./feature-freeze.md)
- 验收计划 / 结果：[acceptance.md](./acceptance.md)、[acceptance-report.md](./acceptance-report.md)
- 本版本升级注意：[releases/26Q4.09.BT-D.01.md](./releases/26Q4.09.BT-D.01.md)
- 项目总览：[../README.md](../README.md)

### 早期 SQLite 升级检查

若 instances 仅含 id、name、kind、created_at 四列，空表会保留为 instances_legacy_metadata 并创建当前表。非空表不能还原启动参数，服务会拒绝启动。保持旧库离线副本，使用旧版核对完整实例配置后再迁移，不要手工删除记录。迁移旧版逐事件登录记录时保留 login_attempts_legacy_events。升级失败时恢复整套旧版离线备份。

## 任务、重启与世界重置

- 数据库中的 `control_state` 保存计划任务、下次运行时间和连续失败次数。SQLite 的 `state.json` 用于兼容迁移。数据库已提交后，镜像写入异常只记录告警。调度器在执行前先写入下次运行时间。若控制端在预留后异常退出，该次执行可能跳过，恢复后不会立即重复下发。失败后 60 秒重试，连续 5 次失败后停用。删除实例同时删除它的任务。
- 实例崩溃且启用自动重启时，依次等待至少 2、4、8、16、32 秒。连续 5 次重启后再次退出将停止自动启动。手动启动重置计数，上次自动重启后运行满 10 分钟再次退出也重置计数。新建实例容器由面板控制重启。旧容器需停止并重建后才能应用该策略和 Podman 日志设置。
- 重置前先备份并停止本地实例。`POST /api/v1/instances/{id}/worlds/{world}/reset` 要求 JSON 请求体 `{"confirm":"世界原名"}`，名称须与 URL 解码后的世界名完全一致。仅允许重置具有非空普通 `level.dat` 的世界目录。无此文件的独立维度目录需要人工核对。操作会删除整个世界目录。
