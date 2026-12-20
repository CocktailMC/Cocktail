# BT-D Linux 容器实测记录

2026-12-19 在 WSL2 Rocky Linux 10.2 x86_64 对照测试 Linux B63 发布包与本地工作树离线构建的 control、init 和 runtime。测试使用 rootful Docker 29.10.2 和 Podman 6.1.4 兼容 API，独立 socket、存储和网络命名空间，vfs 存储驱动。未覆盖 rootless、远程引擎、外网拉取和真实游戏存档。

通过 control HTTP API 创建实例和容器 Unit，用两个引擎各自的 inspect 核对实际归属。预载 BusyBox 1.37.0，Podman 默认用完整名称 `docker.io/library/busybox:1.37.0`。容器内 HTTP 服务监听 25565，映射端口应返回 `READY`。实例接收两条 stdin 命令，收到 stop 后延迟一秒写入 `SAVED`。Unit 使用带空格的绝对目录，两次 exec 写入文件，收到 SIGTERM 时追加 `TERM`。

## B63 对照

- 实例默认工作目录为相对路径，两个引擎都启动失败。Docker 拒绝相对路径挂载，Podman 在服务进程目录下解析路径并报 statfs 找不到目录。手工指定绝对路径后，两边都能映射端口、收命令并写入挂载目录。
- 单引擎容器 Unit 在完整镜像名和绝对目录下通过端口、exec、停机和删除检查。Unit 日志接口返回空数组。
- 双引擎可见时，实例 API 显示 Podman，实际运行在 Docker。仅暴露 Podman 时，请求 Docker 的实例也能在 Podman 上启动。双引擎下指定 Podman 的 Unit 归属正确。
- Podman 使用 journald 日志和 file 事件后端时，runtime 日志明确报告不支持 follow，实例控制台只有输入记录。保留 file 事件后端并将日志驱动改为 k8s-file 后能读取 stdout。该现象与配置组合有关。

## 修复前的工作树复测

| 可见引擎 | 请求 | 实测结果 |
| --- | --- | --- |
| Docker | Docker 实例和 Unit | 默认实例目录可用，端口与命令通过，分别写入 SAVED 和 TERM |
| Podman | Podman 实例和 Unit | 使用完整镜像名和 k8s-file，结果同上 |
| 两者 | Podman 实例和 Unit | 实例运行在 Docker，Unit 运行在 Podman |
| Podman | Docker 实例 | API 仍显示 Docker，实际运行在 Podman |
| Podman | 短名 busybox:1.37.0 的 Podman Unit | 已预载镜像，仍发起拉取，隔离网络下激活返回 400 |

两种单引擎实例的日志接口均读到 stdout，Unit 日志仍为空。停止后检查两端均无残留测试容器。B63 的绝对路径对照只证明了命令和挂载可用，未据此判定延迟保存成功。

## 修复与回归检查

1. control 和 agent 通过 RPC 传递实例指定的引擎，init 用同一连接负责命令、日志、监控、停止和清理。重接管时检查引擎身份。连接时核对服务端 version 的 Components，拒绝错配和无法识别的端点。部署时应同步更新 control、init 和 runtime，并重启旧的 runtime。
2. Unit 启动时直接在指定引擎上 inspect 镜像，仅当引擎返回 404 时自动拉取。离线复测预载的完整标签和请求的短名称分别为 `docker.io/library/busybox:1.37.0` 和 `busybox:1.37.0`。
3. 新建 Podman 容器使用容器级 `k8s-file` 日志驱动。复测时服务仍使用 journald 默认日志和 file 事件后端。已有容器需要重建才能应用此配置。Unit 日志接口仍为空。

最终构建在双引擎下分别指定 Docker、Podman，并在仅 Podman 可用时再次指定 Podman。三组各创建一个实例和一个 Unit，均在指定引擎运行，端口返回 READY。实例控制台读到两条命令回显并在停机后写出 SAVED，Unit 两次 exec 均写入挂载目录且停机写出 TERM。六次删除均返回 204，两个测试引擎均无残留容器。两组 Podman 测试均使用短镜像名。

仅提供 Docker 时请求 Podman 返回 400，错误指出端点实际提供 Docker。仅提供 Podman 时请求 Docker 返回 404，错误指出缺少 Docker 套接字。两组都检查了两个引擎，均未创建容器。Linux 上 `cargo test --locked --offline -p cocktail-init --lib` 的 31 项测试全部通过。

## 当前签名分支的复测入口

手动运行 `E2E verify` 工作流可在同一台 Linux 主机上依次验证 Docker 和 Podman。使用签名测试包，预载 BusyBox 1.37.0，Podman 使用当前用户的本地套接字。脚本通过引擎 CLI 核对容器归属，每个实例与 Unit 各执行两轮，检查端口响应、挂载写入、命令、延迟保存、清理及复用。以上历史记录不代表本次工作流运行结果。
