# Cocktail 运维手册

> 事实基线：2026-12-17 工作树（AT-D），依据 `.review/doc-audit.md`（下称"审计"）H/E/F 章、`.review/修复报告.md` 与打包脚本。
> 标注约定：**未验证** = 静态可见但本轮未实测；**待确认** = 审计未逐行核对的目标环境细节。
> 本手册不重复 [README](../README.md) 的功能与安全说明，只写部署、配置与排障。

## 1. 平台与产物

| 平台 | 产物 | 运行时形态 |
|---|---|---|
| Linux x86_64 | `.deb` / `.rpm` / tar.gz | detached：`cocktail-runtime.service` 常驻，`cocktail-control.service` 提供 API |
| Windows | zip 便携包；MSI（可选产物） | embedded：control 以子进程方式拉起 `cocktail-init` |
| 容器 | 无官方镜像（实例可用 Docker/Podman 运行，控制面本身不提供镜像） | — |

- 打包入口：Linux `python3 scripts/package_linux.py`（deb/rpm，缺 `nfpm` 自动下载）；Windows `scripts/package-windows.ps1`（zip）、`scripts/package-windows-msi.ps1` + `packaging/windows/Cocktail.wxs`（WiX v3，CI 视为 optional）。
- Linux 安装包 payload 至少包含 `cocktail-control`、`cocktail-init`、`cocktail-runtime` 三个二进制与管理端静态站点（`install-smoke.yml` 断言）。
- 版本来源：发布流水线从 git tag 计算并注入 `Cargo.toml` / `admin/package.json` / `/health`；本地工作树 semver 为 `26.4.8-AT-D-01`（映射到产品版本 `26Q4.08.AT-D.01`），**不会自动跟随 tag**。当前阶段 AT-D；最新公开版本 `v26Q4.07.DT.01`，`v26Q4.08.AT-D.01` **尚未发布**（需维护者在 Actions 手动发布，见 [development.md](./development.md)）。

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
cocktail-control.service   # 控制面 HTTP + WS，默认 0.0.0.0:11011
```

### 2.2 常用命令

```bash
sudo systemctl status cocktail-control cocktail-runtime
sudo systemctl restart cocktail-control
sudo systemctl restart cocktail-runtime   # 会使由它监督的实例进入重连/接管流程

# 停止自动拉起 runtime（停止后不会被 control 自动重拉）
cocktail-control stop-runtime
```

- 数据目录为 `/var/lib/cocktail`（安装冒烟以此作为工作目录/数据根）。
- 环境变量文件 `/etc/cocktail/cocktail.env` 由 systemd `EnvironmentFile=` 加载；修改后需 `systemctl restart` 才生效。
- systemd 服务运行用户、`WorkingDirectory` 以 `packaging/systemd/` 单元文件为准（**待确认**）。

### 2.3 首次启动

1. 启动服务后访问 `http://<host>:11011`。
2. 未初始化时进入 setup 页，`POST /api/v1/setup` 创建最高管理员（superadmin）。
3. 立即按 [安全文档](./security.md) 加固：改绑定地址、配 TLS 反代、设置 `COCKTAIL_COOKIE_SECURE=1`。

## 3. Windows 安装

### 3.1 zip 便携包

- 解压即用，数据默认在包内 `data\`（与 exe 同级，便携模式）。
- 运行 `cocktail-control.exe`；Windows 上运行时为 embedded（`cocktail-init` 子进程）。
- 建议以**管理员**运行：全局防火墙/netops 功能需要管理员权限（IPv4 `SetTcpEntry` 即时踢连接；IPv6 仅能靠防火墙规则）。

### 3.2 MSI（可选）

- 由 `scripts/package-windows-msi.ps1` + WiX v3 生成；CI 中为 optional 产物。
- 安装路径、服务注册方式与实际文件名**未验证**；正式部署前请以 `packaging/windows/Cocktail.wxs` 为准。

### 3.3 便携模式注意事项

- 控制面退出会带走 `cocktail-init` 子进程；需要"关面板不关实例"时使用 Unix detached，Windows 不支持。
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

迁移步骤（离线）：

```bash
sudo systemctl stop cocktail-control cocktail-runtime
sudo tar -C /var/lib -czf cocktail-data-$(date +%F).tar.gz cocktail
# 目标机恢复后确保 master.key 权限 0600，属主与运行用户一致
sudo systemctl start cocktail-runtime cocktail-control
```

- 目录根可通过 `COCKTAIL_DATA_DIR` 改到其他路径。control、runtime 和插件宿主应使用相同的目录；systemd 的两个服务均读取 `/etc/cocktail/cocktail.env`。
- 从旧版已设置 `COCKTAIL_DATA_DIR` 的部署升级时，数据库、状态、密钥、备份、日志等可能仍在默认 `data/`。先停止两个服务并备份，再将原数据合并到配置的目录，保留现有实例文件及数据库中的工作目录路径。确认旧数据迁移完成后再启动服务。
- 升级旧版 SQLite 前备份 `data/state.json`，迁移完成后数据库保存计划任务；备份 `data/master.key`。外部数据库部署还需要备份服务端数据库及 `data/database.json`、`data/.database.key`。
- **未验证**：跨版本 SQLite schema 迁移脚本（`db.rs` 启动时建表，未见显式 migration 框架）。

### 首次部署数据库与主备切换

启动 Cocktail 后，首次部署向导会要求选择 PostgreSQL（推荐）、SQLite 或 MySQL。SQLite 自动创建本地 `data/cocktail.db`。PostgreSQL / MySQL 使用现有的专用空数据库和具有建表、建索引、读写数据权限的账号，例如：

```text
postgresql://cocktail:<password>@db-primary:5432/cocktail?sslmode=verify-full
mysql://cocktail:<password>@db-primary:3306/cocktail?ssl-mode=verify_identity
```

密码若包含 URL 保留字符，需要进行 URL 百分号编码。连接检测通过后，安装向导初始化数据库表、写入集群标识并创建管理员。已有初始化数据的数据库禁止重复初始化；已有 SQLite 部署升级时沿用原数据库，跨引擎迁移需要安排离线数据迁移。

要启用数据库冗余，填入主库和备库连接地址，两个地址应连接同一个数据库集群、同名数据库。部署时主库必须可写，备库必须只读且复制主库的数据。Cocktail 在初始化时等待备库同步集群标识；连接池每次分配连接时检查可写状态和集群身份。主库不可用或失去写入角色后，连接池会尝试已晋升并同步的备库。已经开始的事务留在原连接，失败后由调用者重新发起操作，避免重复执行数据库写入；切换后不会在旧主库恢复连接时主动抢回写入角色。

主备复制、旧主库隔离与故障晋升由数据库高可用系统提供，例如 PostgreSQL 的 Patroni 管理集群或 MySQL InnoDB Cluster。请配置合适的同步复制策略以满足数据丢失容忍度。SQLite 是单机数据库，应使用 SQLite 在线备份或冗余文件系统；应用层自动主备切换用于 PostgreSQL / MySQL。数据库冗余不等同于 control/runtime 多实例高可用。

`/api/v1/health` 返回 `database_kind`、`database_redundant` 和 `database_endpoint`（`primary`、`standby` 或 `local`）。配置凭据加密保存于数据目录，迁移外部数据库部署时需将配置、配置密钥与数据库备份一起保存。

## 5. 环境变量全表

所有变量均可写入 `cocktail.env`（Linux）或进程环境（Windows）。"默认"列为代码默认值。

| 变量 | 默认 | 作用 |
|---|---|---|
| `COCKTAIL_BIND` | `0.0.0.0:11011` | 控制面监听地址；非 loopback 仅 warn，不会自动改 |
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
| `RUST_LOG` | 无 | tracing 过滤（如 `info`、`cocktail_control=debug`） |

注意：

- `COCKTAIL_API_TOKEN` 与 `COCKTAIL_PLUGIN_TOKEN` 语义完全不同（owner vs 受限 plugin），泄漏影响差别巨大，见 [安全文档](./security.md)。
- 修改 `COCKTAIL_BIND`、Cookie、CORS、代理类变量后必须重启 control。

## 6. 端口与防火墙

| 端口 | 用途 | 说明 |
|---|---|---|
| 11011/tcp | 控制面 HTTP + WS | 默认 `0.0.0.0`，**明文**；生产请置于 TLS 反代后并改绑定为 `127.0.0.1:11011` |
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

### 9.2 整机备份（运维功能）

```bash
sudo systemctl stop cocktail-control cocktail-runtime
sudo tar -C /var/lib -czf cocktail-full-$(date +%F).tar.gz cocktail
sudo systemctl start cocktail-runtime cocktail-control
```

- 必须包含 `data/master.key`；旧版升级还需要 `data/state.json`。外部数据库需使用相应数据库的备份工具，并保留 `data/database.json` 与 `data/.database.key`。
- 热备份不可靠：SQLite 需用 `sqlite3 data/cocktail.db ".backup ..."` 或停机复制。
- 恢复后检查 `data/` 属主与 `master.key` 权限（Unix 0600）。

## 10. 升级与回滚

**升级到 AT-D（`26Q4.08.AT-D.01`）**：本版本是 AT-D 开发者验收版，不是 GA；升级前先读 [releases/26Q4.08.AT-D.01.md](./releases/26Q4.08.AT-D.01.md) 的 `Upgrade notes`。本版本没有显式 SQLite schema 迁移脚本；跨版本 schema 反向兼容未验证，升级 / 回滚前必须备份 `data/`（含 `master.key` 与 `state.json`）。升级后 `/api/v1/health` 应显示 `26Q4.08.AT-D.01` / release `26Q4`。

1. 停止 `cocktail-control`（detached 模式下 `cocktail-runtime` 可继续跑实例）。
2. 备份 `data/`（含 `master.key` 与 `state.json`；计划任务只存于 `state.json`）。
3. 安装新版本包（deb/rpm）或替换 zip 内二进制与 `web/` 静态目录。
4. 启动服务，检查 `/api/v1/health` 的版本与 `status=ok`、管理端可打开、实例热接管是否正常。
5. 回滚：装回旧版本包 + 恢复备份的 `data/`；**未验证**：跨版本 SQLite 反向兼容性。

注意：

- 只替换二进制而不替换 `web/` 会出现新旧前端/后端不匹配（API 变更时页面报错）。
- detached manager 版本与 control 不一致时行为未验证；升级建议同时重启两个服务。
- 升级到 AT-D 的行为变化（Cookie 变为 HttpOnly + SameSite=Strict、关闭 / 重绑 2FA 需密码 + TOTP、插件 Token 降权、`fleet/bulk` 删除需 `settings`、世界导出 / 下载改落 `data/exports/`、备份恢复要求实例已停止并先做快照、计划任务仍只存 `state.json` 等）见发布说明的 `Upgrade notes`；升级前先核对自动化脚本与插件。

## 11. 日志与排障

| 日志 | 位置 | 用途 |
|---|---|---|
| 控制面 | systemd journal（Linux）/ 控制台窗口 | `journalctl -u cocktail-control -f` |
| 运行时管理器 | `data/logs/runtime.log` | detached 拉起、churn、重连 |
| supervisor 服务 | `data/logs/services/` | 托管子进程输出 |
| 实例控制台 | `data/logs/<id>.console.log` | 也可在管理端控制台 tab 看 |
| 审计 | SQLite `audit_log`（主）+ `data/audit.jsonl` | 管理端审计页按操作者/动作/实例/关键字过滤 |

`RUST_LOG` 控制详细程度，例如 `RUST_LOG=cocktail_control=debug,cocktail_init=debug`。

### 11.1 常见故障

| 现象 | 可能原因 | 处理 |
|---|---|---|
| 启动即报 `Address already in use` | 11011 被占用或重复启动 | `netstat -ano \| findstr 11011`（Win）/ `ss -ltnp \| grep 11011`（Linux），停止占用进程或改 `COCKTAIL_BIND` |
| 页面能开但接口 401 | 会话过期（12 天 TTL）或 Cookie 未带上 | 重新登录；确认反代透传 Cookie；HTTPS 下确认 `COCKTAIL_COOKIE_SECURE` 与访问协议一致 |
| 写操作 403 `CSRF` | 缺少 `X-Cocktail-CSRF` 或页面陈旧 | 刷新页面重新登录；脚本调用改用 `COCKTAIL_API_TOKEN` |
| 实例启动提示 EULA | `eula=false` | 管理端实例页接受 EULA（`POST /instances/{id}/eula`），或手工改 `eula.txt` |
| JRE 下载失败 | 无外网/代理未配/镜像不可达 | 配 `COCKTAIL_PROXY` 或预置 `data/java/`；已部署实例检查 `data/instances/<id>/runtime/jre`（meta 与 `java -version` 不符会重建） |
| Docker 不可用 | 未装 Docker/Podman 或 `DOCKER_HOST` 错 | `GET /api/v1/docker/status` 查看；修复引擎或改 `DOCKER_HOST` 后重启 |
| 容器 Unit 启动即失败 | `workdir` 用了相对路径被当 bind mount | 改成绝对路径（**未实测**） |
| Windows 网络功能报错 | 未以管理员运行 | 以管理员身份启动；IPv6 踢连接本就缺失 |
| Windows 密钥文件担心可读 | 仅 Unix 设 0600，Windows 无 ACL | 依赖 NTFS 目录权限加固（**未验证**） |
| 面板 503 `db_unavailable` | SQLite 连接池不可用/文件被锁 | 检查磁盘空间、文件权限、是否有第二个进程写同一 DB |
| 节点显示在线但操作无响应 | 心跳无超时、命令丢失 | 重启 agent；注意 agent 重启不会 adopt 运行中实例（已知缺陷） |

## 12. 权限与运行身份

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
- 本版本升级注意：[releases/26Q4.08.AT-D.01.md](./releases/26Q4.08.AT-D.01.md)
- 项目总览：[../README.md](../README.md)
