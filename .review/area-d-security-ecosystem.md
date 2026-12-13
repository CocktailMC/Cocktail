# D 区审查：安全 / 身份 / 插件 / 社区 / 文档与 CI

审查对象：`crates/cocktail-control/src/{auth,identity,crypto,totp,secrets,hardening,plugins,plugin_bridge,community,qqbot,tutorials,release_check,i18n,openapi,rbac,workflow,backup,storage,metrics,ops_extra,diagnostics}.rs`、`crates/cocktail-plugin-sdk`、`crates/plugins/*`、`dotnet/**`、`.github/workflows/*`、`README.md`、`项目方案.md`、`.trae/documents/*`。
方法：只读静态审查 + 调用点检索（`crate::X` / `X::` 全仓引用）+ 文档逐条核对；未运行构建/测试，未做动态渗透测试。

## 1. 结论摘要

本区最不成熟的三块：**① 安全宣称与实现存在系统性偏差**——README 用表格宣称"后端 HttpOnly; SameSite=Strict Cookie"，实际后端从不 `Set-Cookie`，前端把 token 写进 localStorage 和非 HttpOnly Cookie；2FA 可被任意已登录会话一键关闭且无需二次验证；**② 插件权限模型是"合作式"而非强制式**——控制面把插件 Token 当超管并免 CSRF，权限检查主要发生在插件自己的 SDK/宿主函数里，插件包无签名、无来源校验；**③ 大量"看起来已完成"的安全/门户/文档能力是死代码或虚构契约**——10 个后端模块（约 235 KB、约 130 个单测）没有任何生产调用点，OpenAPI 文档声明的 75 个端点中约 20 个在真实路由里不存在，SSO/OIDC/LDAP 整套实现零接线。此外，手写 SHA-256/HMAC/HKDF/ChaCha20-Poly1305 与手写 RSA/JWT 增加了审计面，CI 的 Linux-only 覆盖与"Windows 一等公民"定位不匹配。

## 2. 发现清单（按严重度排序）

| 编号 | 功能 | 证据（file:line） | 不成熟表现 | 影响 | 严重度 | 建议 |
|---|---|---|---|---|---|---|
| D-01 | 凭据存储（文档 vs 实现） | `README.md:131`（"后端 `HttpOnly; SameSite=Strict` Cookie"）；`admin/src/api.ts:426-465`（token 写 localStorage + `document.cookie=...SameSite=Lax`，无 HttpOnly）；`crates/cocktail-control/src/lib.rs:865-869,1019-1028`（后端只读 Cookie 头，全仓无 `Set-Cookie`） | 前端把会话 token、CSRF token 都放在 JS 可读位置；真正的 Cookie 由 JS 写入且非 HttpOnly、SameSite 是 Lax 不是 Strict。README 安全表格给出的是不存在的机制 | 任意 XSS（插件面板、依赖、内嵌内容）即可窃取会话并横向操作；安全评审会基于错误文档做出结论 | P1 | 要么后端真正下发 `Set-Cookie: HttpOnly; SameSite=Strict; Secure`（前端不再持有 token），要么把 README 改成"Bearer + localStorage（XSS 风险已知）"；CSRF 改双提交 Cookie |
| D-02 | 2FA 关闭/重置 | `crates/cocktail-control/src/api/handlers/auth.rs:482-519`（`totp_disable` 只校验登录 token，不要求密码/ TOTP/恢复码）；`:353-390`（`totp_setup` 任意会话可重置 pending secret）；`:495-503`（该路径还接受 `COCKTAIL_API_TOKEN`） | 2FA 作为"账号最后一道锁"却可被会话持有者静默解除；恢复码能力写在 `ops_extra.rs`（完整实现 + 单测）但未接线；禁用只落审计不阻断 | 会话被劫持后攻击者可先关 2FA、改密码，持久化控制权；与 README 的 2FA 安全叙事不符 | P1 | `totp_disable` 要求当前密码 + TOTP 双因子；`totp_setup` 重置需重新验证密码；恢复码接数据库与 UI |
| D-03 | 插件权限模型 | `crates/cocktail-control/src/lib.rs:896-948`（`plugin_token` 命中即视为超管角色、跳过 CSRF）；`dotnet/Cocktail.PluginHost/PluginRuntime.cs:32-40`（插件宿主用 `COCKTAIL_API_TOKEN`/`COCKTAIL_PLUGIN_TOKEN` 作为全局 Bearer）；`dotnet/Cocktail.Sdk/CocktailClient.cs:166-357`（权限检查在插件进程内，可绕过）；`crates/cocktail-control/src/plugin_bridge.rs:982-1011`（WASM `deny_control` 只覆盖 instances/nodes/files，`/instances` 任意写=控制台命令）；`plugins.rs:320-540`（依赖解析完整，但无签名/来源校验）；`plugin_bridge.rs:137-186`（`data/plugins` 自动加载） | 控制面无法区分"插件通过 SDK 发起的调用"和"插件直接拿 Token 发起任意调用"；插件 manifest 权限是合作约定，不是服务端强制边界；插件包无签名/哈希白名单（roadmap 自己也把签名推到 P6） | 一个恶意/被供应链污染的插件（WASM 或 .NET）可获得 owner 级 REST 权限（删实例、读文件、跑命令），权限声明形同注释 | P1 | 给插件签发受限 token（scope 化、按 manifest 权限生成、服务端校验），不要把 owner token 交给插件宿主；插件包安装时签名/哈希校验；WASM host function 按"能力"而非路径前缀白名单 |
| D-04 | 手写密码学 | `crates/cocktail-control/src/crypto.rs:1-523`（自实现 SHA-256/HMAC/HKDF/ChaCha20/Poly1305，含 RFC 向量测试）；`crates/cocktail-control/src/identity.rs:51-266`（自实现 BigUint modexp + RS256 校验）；`Cargo.toml:22-49`（无 `sha2`/`chacha20poly1305`/`jsonwebtoken` 依赖） | 关键加密原语全部手写维护；虽通过 RFC 测试向量，但无模糊测试、无第三方审计、无侧信道评估；identity.rs 的 RSA 实现还叠加在死代码上 | 加密实现任何偏差会静默破坏 2FA secret、容器 env、webhook secret 的机密性；未来接线 SSO 时风险放大 | P2（若计划接线 SSO 升 P1） | 优先用 RustCrypto 成熟 crate 替换自实现；至少为解密路径加属性/模糊测试；把 identity.rs 移出编译或明确标注 experimental |
| D-05 | 死代码模块群 | 全仓引用检索：`crate::rbac`、`crate::i18n`、`crate::openapi`、`crate::workflow`、`crate::identity`、`crate::backup`、`crate::storage`、`crate::metrics`、`crate::ops_extra`、`crate::diagnostics` 均为 0 调用点；对应 `lib.rs:5,9,14,18,20,22,24,27,29,35,38,44,47`；各文件 `#[cfg(test)]` 单测：identity 20、storage 20、rbac 19、workflow 18、ops_extra 14、openapi 10、diagnostics 9、metrics 8、backup 5、i18n 7（合计约 130 个，占仓库 347 个单测的 ~37%） | 约 235 KB 的"完整实现 + 单测"从未被产品调用：自定义 RBAC（角色继承/临时授权/API Key/密码策略）、内容寻址备份、S3/WebDAV、Prometheus/告警、Webhook 重试、workflow 引擎、SSO、i18n、诊断、OpenAPI | 评审/新成员看到"单测全绿"会误判能力已就绪；修复可能落在死代码（A-09 的备份 ID 修复就是例子）；维护成本与安全面持续扩大 | P1 | 逐模块决策"接线/删除/移入 experimental"，CI 加 `cargo udeps` 或 `#![deny(dead_code)]`（test 除外）；测试统计区分"可达代码测试" |
| D-06 | 权限词表与路由鉴权 | `crates/cocktail-control/src/auth.rs:145-268`（实际权限只有 ~38 项，`can()` 对 superadmin 直接放行）；`crates/cocktail-control/src/rbac.rs:8-50`（另一套 42 项 ALL_PERMISSIONS，未接线）；`admin/src/App.tsx:119` 使用 `perm:'network'`（后端词表不存在，见 C-04）；`crates/cocktail-control/src/lib.rs:669-805`（`required_perm` 全凭 URL 后缀硬编码，兜底 `settings`/`view`） | 同一产品里存在三套权限定义（auth.rs 硬编码、rbac.rs 全量模型、前端字符串），互不校验；新增写路由默认落入 `settings`，没有集中式 route→permission 注册表，也没有针对"未映射路由"的告警/CI 检查 | 权限语义随路由增加悄悄漂移；UI 会出现"菜单不可见/按钮可见但 403"；很难做权限矩阵回归 | P2 | 用一张 `RoutePerm` 表同时生成鉴权与 OpenAPI；删除/接线 rbac.rs；CI 断言每条写路由都显式映射且权限词在词表内；前端权限从后端 `/auth/me` 实时同步 |
| D-07 | 默认监听与传输 | `crates/cocktail-control/src/lib.rs:619-630`（默认 `0.0.0.0:11011`，非 loopback 仅 `warn`）；`README.md:143`（建议显式设 `127.0.0.1`） | 安全默认缺位：默认把未加密 HTTP 面板暴露到所有网卡，登录密码/会话 Bearer 可被同网段嗅探；TLS 完全依赖用户自己加反代 | 家庭/公司内网一次默认部署即产生凭据暴露面；与"本机单机面板"的定位不符 | P2 | 默认改 `127.0.0.1:11011`；非 loopback 时要求显式 `COCKTAIL_ALLOW_INSECURE_BIND=1` 或强制 HTTPS 提示 |
| D-08 | Token 走 URL | `crates/cocktail-control/src/lib.rs:870-883`（query token 解析）、`:1010-1017`（仅 files/worlds/backups download、logs/ws、events/ws 允许）；`crates/cocktail-control/src/api/mod.rs`（无 `/backups/download` 路由，该白名单分支是死的） | 下载/WS 允许 `?token=` 传会话 token；token 会进入浏览器历史、反代/访问日志、Referer（虽然有 `no-referrer`，但服务端日志无法避免） | 会话 token 泄漏面扩大；日志被读取即可冒用会话 | P2 | 改用一次性短时签名 URL（download ticket）或依赖 HttpOnly Cookie；删除死分支 |
| D-09 | 登录锁定/限流 | `crates/cocktail-control/src/auth.rs:27-93`（进程内 `HashMap` 失败表，`len>=4096` 时 `table.clear()`）；`:43-46`（只保留 10 分钟窗口内的键）；`state.rs:125-127`（令牌桶 5 capacity、0.2/s 回填）；`api/handlers/auth.rs:145-150`（限流键=对端 IP+用户名） | IP 维度锁定完全在内存：进程重启即清零、多副本部署各算各的；达到 4096 个 key 时清空整表，会同时清掉已锁定账号的锁定状态（可被"随机用户名洪水"绕过）；READMe 的"5 次/10 分钟"实际是 DB 用户名维度 + 内存 IP 维度的混合，口径不清晰 | 暴力破解防护可被重启/多实例/洪水削弱；审计与运维难以解释锁定状态 | P2 | 锁定状态落 SQLite（含 IP 维度与到期时间）；不要用 `clear()` 淘汰，改为 LRU + 过期淘汰；限流参数与 README 对齐并暴露设置项 |
| D-10 | 审计覆盖与语义 | `crates/cocktail-control/src/util.rs:387-419`（同时 append `data/audit.jsonl` 与 sqlite `audit_log`）；`README.md:137`（"写操作落 data/audit.jsonl"）；未审计的写路径：A-19（properties/插件启停/计划任务）、B-12（Unit 全部操作） | "写操作必审计"不成立：一批高危写操作没有 audit 调用；审计双写两份存储，失败只忽略（`let _ =`），没有一致性保证；README 只提 jsonl，隐藏了 sqlite 主存储 | 事故复盘/合规时审计记录不完整；双写不一致会导致审计页与文件对不上 | P2 | 在中间件层统一记审计（actor+method+path+关键参数摘要），而不是每个 handler 手写；单一存储为主、文件为导出 |
| D-11 | 插件宿主认证 | `dotnet/Cocktail.PluginHost/Program.cs:138-155`（`COCKTAIL_PLUGIN_TOKEN` 未设置时 `PluginAuth.Ok` 直接返回 true）；`plugin_bridge.rs:93-98`（宿主地址来自 `COCKTAIL_PLUGIN_HOST`，默认 `wasm://in-process`） | .NET 插件宿主的管理面在 token 缺失时 fail-open；监听地址由环境变量决定，配置失误即把插件管理面暴露到网络（可 reload/启停插件、注入事件） | 插件管理面被未授权访问可导致任意插件执行/禁用，进而配合插件权限取得控制面能力 | P2 | token 为空时拒绝启动或仅允许 loopback；宿主只监听 127.0.0.1；启动时强制校验 token 存在 |
| D-12 | SSO / OIDC / LDAP | `crates/cocktail-control/src/identity.rs:505-761`（OidcProvider/LdapConfig/SsoUser/JWT 校验全套实现，含 group→role 映射，默认角色 observer）；全仓无 `crate::identity` 调用点；`项目方案.md:358-362`（SSO 属 Enterprise Phase 4） | 一整套企业身份能力以"看起来已完成"的形态放在代码里：无路由、无配置项、无 UI，但代码和注释暗示已支持；role 映射的默认 observer 一旦接线成为安全关键 | 误导集成方与审计方；未来接线时缺少安全评审的入口 | P2 | 移到 `experimental/` 或删除；若保留，README/代码顶部大字标注"未接线，勿用于生产" |
| D-13 | i18n | `crates/cocktail-control/src/i18n.rs:1-200`（中英文键表，7 个单测）；全仓无 `crate::i18n` 调用；handlers 全部硬编码中文；`openapi.rs:599` 声明 `/api/v1/i18n/{lang}` 端点（不存在） | 国际化是纯装饰：无 API、无前端消费、后端返回固定中文；同时 OpenAPI 虚构了 i18n 端点 | 海外用户/英文部署无法使用；文档与实现不符 | P2 | 删除或接入（前端 i18n + 后端错误码化）；至少不要让 openapi 单方面宣称 |
| D-14 | OpenAPI 文档 | `crates/cocktail-control/src/openapi.rs:12-612`（声明 75 个端点，其中 `/ready`、`/metrics`、`/roles`、`/grants`、`/apikeys`、`/sessions`、`/alerts`、`/workflows`、`/storage`、`/i18n`、`/openapi.json` 等约 20 个在 `api/mod.rs` 中不存在）；`openapi.rs:607` 声明自身端点，但 `lib.rs:22` 仅 `mod openapi`，无任何调用/路由；测试 `openapi.rs:760-848` 只验证 JSON 结构 | 对外 API 文档是"幻想契约"：既不可访问，也与真实路由（尤其 P3a 的 units/jobs）脱节；测试只保证 JSON 合法，不保证路由存在 | 第三方/自动化集成按文档调用必然 404；评审无法把它当契约 | P2 | 从真实路由表生成并注册 `GET /api/v1/openapi.json`；补 Unit/Job 端点；加"文档中每条 path 必须存在于 Router"的测试 |
| D-15 | 社区/门户/QQ/教程深度 | `crates/cocktail-control/src/community.rs:67-131`（BanRegistry）、`:360-410`（TicketQueue）、`:621-655`（PublicPortalConfig/appeal_url）完整实现，但 `api/handlers/community.rs` 直接用 `db::*`（未用这些结构），玩家自助门户无路由；`qqbot.rs:1-260`（仅 `send_text` 单向通知，无入站事件、无重试队列）；`api/handlers/tutorial_api.rs:41-44,90`（教程进度在内存、单 key "local"、列表恒空进度） | 对外叙事里的"社区/工单/申诉/教程"只完成到"运营者能看列表"：玩家无法自助申诉/查看进度；QQ 只是告警通道，不是机器人；教程进度刷新即丢且多用户共用 | 社区能力不可自助闭环，运营仍靠人工；功能容易被误解为已具备 | P2 | 明确定位（运营后台 vs 玩家门户）；若要门户，把 PublicPortalConfig 接线并加玩家侧路由；教程进度落 SQLite 按用户；QQ 增加入站命令或明确"只做告警" |
| D-16 | CI 与主打平台 | `.github/workflows/checks.yml:1-45`（clippy/test 只跑 ubuntu-latest，Windows 代码不参与单测）；`windows-smoke.yml`（只构建 zip + health 探活，不跑功能测试）；`e2e-verify.yml`（只 linux）；`stress-windows.yml`（仅 `stress/**`/`feat/**` 与手动触发） | 产品把 Windows 作为一等平台（winnet/命名管道/IP Helper 大量 Windows 专属代码），但 CI 没有 Windows 单测/e2e；B-01 这种"Windows 上 process Unit 100% 启动失败"只能靠人工发现 | Windows 回归长期不可见；首发平台的核心路径可能已经坏了没人知道 | P2 | 把 `cargo test` 扩到 windows-latest；Windows smoke 增加"创建/启动/停止 Unit 与实例"的脚本化断言；关键平台加 e2e 冒烟 |
| D-17 | 版本与仓库卫生 | `Cargo.toml:17`（`26.4.11-DP`）vs `README.md:191`（`dist/cocktail_0.1.0_amd64.deb`）vs `crates/cocktail-control/src/lib.rs:630`（日志 `v0.1`）；`git ls-files .kagent` 显示 `.kagent/events.ndjson` 1.4 MB、`.kagent/symbols.json` 1.1 MB 已入库；工作树根有 `Build Everything.pptx`（897 KB）、`Build Everything-images/`、`data/` 运行态文件；`项目方案.md:34` 仍写"认证：单一 super-admin"（实际已有五档 RBAC） | 版本号三处不一致；大体积自动生成物/二进制资料入 main 分支；架构文档过期到与代码相反 | 发布/升级/问题定位时版本对不上；仓库膨胀且评审噪音大；新人按文档理解系统会出错 | P2 | 版本单一来源（构建时注入 UI/日志/包名）；`.kagent` 改 artifact/忽略；文档标注版本与更新时间，CI 检查 README 版本 |
| D-18 | 密钥文件权限 | `crates/cocktail-control/src/secrets.rs:84-98`（`master.key` 仅 `#[cfg(unix)]` 设 0600）；`crates/cocktail-control/src/plugin_bridge.rs:121-135`（`.plugin-token` 同样只处理 unix）；`README.md:150-155`（描述 master.key/加密，未说明 Windows ACL） | Windows 下 `data/master.key`、`data/.plugin-token` 继承目录默认 ACL（通常 Users 可读）；任何本机其他用户/被攻破的低权限进程都能读取主密钥并解密 2FA secret、容器 env、webhook 密钥 | 加密在"同机多用户"威胁模型下失效；与 README 的安全特性表冲突 | P2 | Windows 用 `SetNamedSecurityInfo`/ACL 限制到当前用户；或密钥交由 DPAPI/凭据管理器；README 明确平台差异 |

## 3. 文档宣称 vs 实现差距清单

| 文档宣称 | 实际 |
|---|---|
| 凭据存储：后端 `HttpOnly; SameSite=Strict` Cookie（README:131） | 后端从不下发 Cookie；前端 JS 写非 HttpOnly、SameSite=Lax Cookie + localStorage（api.ts:426-465） |
| 2FA 是账号安全特性（README:129） | 已登录会话可无二次验证关闭 2FA；无恢复码接线（auth.rs:482-519） |
| 审计：写操作落 `data/audit.jsonl`（README:137） | 仅部分写操作审计；Unit、properties、插件启停、计划任务无审计；且实际主存储是 SQLite |
| 多节点 Agent"已具备基础能力"（README:43） | 命令 fire-and-forget、ack 不校验、无心跳超时、agent 重启不能 adopt（B-11/B-18） |
| 通用 Unit 管理非 Minecraft 服务（README:45-93） | Windows 上 process Driver 100% 启动失败（B-01）；无健康检查/自动重启/日志（B-02..B-08）；无 UI（C-02） |
| 项目方案：认证"单一 super-admin"（项目方案:34） | 代码已是五档 RBAC + 2FA；文档明显过期 |
| OpenAPI/端点文档（openapi.rs） | 约 20 个端点不存在，未注册，未覆盖 Unit/Job |
| 安全特性表：RBAC 五档"写操作按路由鉴权"（README:111-121） | 权限词表三套并存、UI 权限词拼错、写路由按 URL 后缀启发式映射，新路由默认 `settings`（D-06/C-04） |

## 4. 建议优先修复顺序

1. **D-03 / D-11（插件信任边界）**：插件 Token 降权为 scope token、宿主 fail-closed、加签名；这是"可安装第三方代码"与"超管 API"之间唯一的隔离带。
2. **D-02 / D-01（账号与会话）**：2FA 关闭二次验证；HttpOnly Cookie 或如实修改文档；query token 改短时票据。
3. **D-05 / D-14 / D-12 / D-13（死代码与虚构契约）**：先删/隔离再谈扩建；把单测统计改成"可达代码覆盖"。
4. **D-04（密码学）**：替换为成熟 crate，至少缩小自实现范围。
5. **D-06 / D-10（鉴权与审计）**：集中式路由权限表 + 中间件审计。
6. **D-07 / D-18（安全默认与密钥权限）**：loopback 默认、Windows ACL。
7. **D-09 / D-08 / D-16 / D-17（健壮性与工程卫生）**：锁定持久化、CI 平台覆盖、版本单一来源、仓库清理。

## 5. 待确认项

- 插件宿主在网络上的实际可达性取决于部署方式（`COCKTAIL_PLUGIN_HOST` 未设置时是 `wasm://in-process`；.NET 宿主通常是本机端口），未在真实部署验证暴露面。
- Windows ACL 继承行为依赖安装目录（`%ProgramData%\Cocktail` 与便携包 `data\` 的默认 ACL 不同），未在目标环境实测。
- `identity.rs` 的 RSA 实现当前不可达，风险等级取决于 P6 是否接线；若接线应按 P1 处理。
