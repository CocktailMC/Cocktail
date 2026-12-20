# Cocktail 文档

## 按任务查找

| 你要做的事 | 入口 |
|---|---|
| 第一次启动并创建管理员 | [快速开始](../README.md#快速开始) |
| 配置 PostgreSQL、SQLite 或 MySQL，验证主备切换 | [首次部署数据库与主备切换](operations.md#首次部署数据库与主备切换) |
| 下载安装器、选择版本、切换语言 | [Cocktail-install r3](../Cocktail-install/README.md) |
| 更改监听 IP 或端口、后台启停、Windows 自动服务、systemd 用户服务 | [网络与服务](../Cocktail-install/README.md#网络与服务) |
| Linux deb/rpm 系统服务、迁移数据、升级和排障 | [运维手册](operations.md) |
| 配置访问权限、会话、双因素认证和令牌 | [安全模型](security.md) |
| 调用接口、处理错误和订阅事件 | [API 参考](api.md) |
| 管理进程和容器，跟踪任务状态 | [Unit、Driver 与 Job](units.md) |
| 理解控制面、运行时与插件的调用关系 | [架构说明](architecture.md) |
| 编译、测试和打包 | [开发指南](development.md) · [管理端开发](../admin/README.md) · [发布工具](../scripts/release/README.md) |

## 数据存在哪里

用 Cocktail-install 管理的便携安装默认把程序放在 `app/`，数据放在同级 `data/`。监听配置 `cocktail.bind` 和后台日志 `cocktail.log` 位于安装根目录。程序回滚不会恢复数据库或监听配置。

- **数据库**保存账号、会话、实例元数据、计划任务、Unit、Job 和审计记录。SQLite 使用本地文件，PostgreSQL 和 MySQL 需要单独备份服务端数据库。
- **数据目录**保存实例文件、世界、备份、密钥和部署配置。外部数据库部署还需保留 `database.json`、`.database.key` 和 `database-writer.json`（如有）。
- **旧版快照** `state.json` 用于 SQLite 兼容和首次迁移。恢复时应优先核对数据库中的计划任务和下次执行时间。

## 版本与验收

[功能冻结范围](feature-freeze.md)说明 AT-D 的变更规则。[验收计划](acceptance.md)列出检查项，[验收报告](acceptance-report.md)记录对应版本的实际结果。核对某次升级时，请同时阅读[版本说明](releases/26Q4.09.BT-D.02.md)和当前运维手册。

尚在试验的模块见[实验目录](../experimental/README.md)。
