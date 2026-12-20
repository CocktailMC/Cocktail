# BT-D Windows Docker Desktop 实测

2026-12-19 · [26Q4.09.BT-D.01+B63](https://github.com/CocktailMC/Cocktail/releases/tag/v26Q4.09.BT-D.01) · Windows x64 发布包已核对 SHA-256。

**B63 未通过，本地修复版通过 Windows Docker Desktop 专项。** 测试范围为 Windows 主机上的 Docker Desktop 4.93.0、Engine 29.8.1、desktop-linux 上下文、Linux x86_64 容器。未测原生 Windows 容器和 Podman。

## 对照定位

同一 B63 发布包在本机 `.tmp` 目录启动时访问命名管道被拒绝，在 `target/b63-baseline` 启动时可正常列出镜像。后者的 Unit 绝对路径挂载通过，实例启动仍返回 HTTP 400，Docker 明确提示 `data/instances/<id>` 必须是绝对路径。路径相关的访问策略未改动。建议从普通应用目录运行，避免从临时目录启动。

## 本地修复版复验

在 0998054 基础上构建调试版，未替换已发布的 B63。通过 Cocktail API 识别 Engine 29.8.1 并列出 BusyBox 镜像。最终本地 ZIP 解压至 `target/docker-fixed-local` 后连续执行 3 次专项脚本，每次实例和 container Unit 各跑 2 轮，共 12 轮，验证端口返回 HTTP 响应、带空格的宿主路径挂载、两次命令写入、停止、移除及复用同名容器和端口。实例额外核对控制台 stdout 和延迟一秒的存档标记，Unit 核对 exec 写入和 SIGTERM 标记。最终 Docker 容器列表为空。从 `.tmp` 运行同一 ZIP 的程序仍报 Windows 错误 5。

当前分支复测前按[签名部署说明](../signing.md)准备测试密钥，在仓库根目录使用默认本地 Docker Desktop 引擎和同一用户。测试会短暂发布随机端口，仅提供隔离的就绪标记。

```powershell
./scripts/package-windows.ps1
docker pull busybox:1.37.0
python scripts/acceptance_docker_windows.py --bin-dir dist/stage-win
```

本次未运行真实 MC 服务端。Unit 的控制台日志采集仍未实现，LIM-18 继续跟踪。以下保留 B63 原始故障记录。

## B63 在 .tmp 目录下的复现与结果

1. 启动 Docker Desktop。首次测试期间系统盘耗尽，Docker CLI 超时。释放空间并重启 Docker Desktop 后复测，以下结论采用恢复后的结果。
2. 用 `docker run --rm --network none busybox:1.37.0 echo OK` 确认引擎正常。在独立临时目录中用带空格的绝对路径挂载到 `/work`，以 `-di` 运行 BusyBox shell，读取标准输入并回显。通过 exec 写入文件，attach 依次发送 first、second、stop，每行以 LF 结束。两轮均能读取日志、在宿主机核对文件、确认退出码 0、移除容器及复用原名。首轮文本模式探针发送 CRLF 时未匹配 shell 的 stop 条件，改用 LF 后通过。
3. 在新的空目录中启动同包 Control 和 init，仅监听回环地址，完成首次设置。健康接口返回 `26Q4.09.BT-D.01`。默认连接下 `GET /api/v1/docker/status` 返回 200、available=false，`GET /api/v1/docker/images` 返回 400。
4. 使用 `busybox:1.37.0`、`/bin/sh` 和空闲端口，分别创建 Docker 实例与 container Unit，均返回 201。实例 start 返回 400，提示未检测到引擎。Unit activate 和 deactivate 返回 400，底层报错为 `ping docker ... client error (Connect): 拒绝访问。 (os error 5)`。Unit 状态为 unknown、healthy=false，普通删除返回 502。未强制删除记录，隔离目录与生产数据分离。
5. 给测试进程指定 Docker Desktop Linux 引擎的原生命名管道后仍失败。独立 Rust 探针用 Tokio 1.53.1 和 Bollard 0.21.1 访问 `docker_engine` 与 `dockerDesktopLinuxEngine`，均复现 Windows 错误 5。尚未确定访问被拒绝的具体原因。

## 原始复验要求

先确认同一 Windows 用户下 CLI 和程序都能访问引擎，保留底层连接错误供诊断。再通过 Cocktail 验证镜像列表、实例和 Unit 启动、端口映射、目录挂载、命令、日志、停止和移除。此次应用未创建容器，以上操作仅有 CLI 对照结果。测试结束后未遗留容器，保留 BusyBox 镜像供复测。
