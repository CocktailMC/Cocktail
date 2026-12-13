# C 区审查：admin/ React 管理端与前后端契约

审查对象：`D:\Cocktail\admin`（36 个 tsx，`App.tsx` 2944 行 / `api.ts` 1726 行）、`admin/vite.config.ts`、`admin/public/*`，并与 `crates/cocktail-control/src/api/mod.rs`、handlers、`.trae/documents/cocktail-orchestration-roadmap.md` 对照。
方法：只读静态审查 + 前后端逐端点比对；未构建、未运行。

## 1. 结论摘要

管理端在"实例日常运维"这条主路径上完成度尚可（创建向导、控制台、备份、文件、属性页都有真实后端支撑），但"安全兜底"和"平台新能力"两块明显不成熟。最不成熟的三个点：**① 删除/重置类不可逆操作大面积没有二次确认**（单实例删除、批量删除、重置世界、删备份均直接执行，而恢复备份反而有确认，确认与否是随机的）；**② 实时通道没有任何断线恢复或断线感知**——WebSocket 一旦断开（控制面重启、网络抖动）状态与指标永久冻结，顶栏仍显示"控制面在线"；**③ 后端已完整落地的通用 Unit / Driver / Job 平台（P3a）在管理端零入口**，与 roadmap P7"通用控制台"缺口一致，但产品对外已按"平台"叙事，属于契约级半成品。此外"全局网络"菜单因权限词拼错（`network`）对所有角色永久隐藏，视频教程进度永远显示 0%，品牌/关于页整批文件仍未提交。

## 2. 发现清单（按严重度排序）

| 编号 | 界面/功能 | 证据（file:line） | 不成熟表现 | 用户影响 | 严重度 | 建议 |
|---|---|---|---|---|---|---|
| C-01 | 危险操作二次确认 | `admin/src/App.tsx:1472-1484`（删除实例）、`App.tsx:1261-1266` + `HomePage.tsx:160-167`（批量删除）、`App.tsx:2053-2065`（重置世界）、`App.tsx:2587-2601`（删除备份）、`App.tsx:2286-2298`（删计划任务）、`AutomationsPage.tsx:179-193`（删规则） | 全部单击即执行；`run()` 直接调 API。对照组：恢复备份 `App.tsx:2572-2583`、删除文件 `App.tsx:2440-2446`、删节点 `NodesPage.tsx:50`、删用户 `UsersPage.tsx:83` 却有 `window.confirm`。确认策略随机，最危险的世界重置（后端 `instance/worlds.rs:55-65` 是 `fs::remove_dir_all` 直接删目录、不备份）反而是无确认的 `btn-danger` | 一次误点即永久丢失实例/世界/备份，无法撤销 | **P0** | 统一封装 `confirmDanger({title, detail, requireName?})`；删除实例/重置世界要求输入实例名确认；重置世界前强制生成一次备份 |
| C-02 | 通用 Unit 控制台 / Driver 表单 / Job 时间线 | `crates/cocktail-control/src/api/mod.rs:13-52`（units CRUD、activate/deactivate/actions、jobs/cancel 全部存在）；`admin/src` 全目录 grep `system/units`、`system/jobs`、`unit-templates`、`unit-drivers` **零命中**；roadmap `.trae/documents/cocktail-orchestration-roadmap.md:30`（自认"没有通用 Unit 控制台、Driver 表单、依赖图、Job 时间线"）、`:343-350`（P7 未开始） | 后端 P3a 已可创建/启停 process/container Unit 并查询 Job，管理端既无 `api.ts` 方法也无任何页面/导航入口；同时无实例到 Unit 的视图映射 | 控制面实际能力无法被发现和使用；声称"通用编排平台"但产品里只看得见 Minecraft，用户无法管理 code-server 等服务 | **P0** | 至少提供只读 Units 列表 + Job 列表（数据已有）；P7 再补 Driver schema 表单与依赖图；短期在"扩展/节点"页挂只读入口 |
| C-03 | 实时通道 / 在线状态 | `admin/src/App.tsx:311-424`（events WS 只有 `onmessage`，无 `onclose/onerror/onopen`、无退避重连）、`App.tsx:475-491`（logs WS 同样无重连、无历史回填）、`App.tsx:870-879`（"控制面在线"仅由 boot 时的 `health` 决定，`App.tsx:253-283` 只在启动时设置） | 控制面重启/网络抖动后 WS 静默死亡：状态灯、TPS/内存/玩家、下载进度全部停在旧值且无任何"实时连接已断开"提示；日志页不再更新但仍显示旧日志；只能整页刷新恢复 | 运维看到的是过期数据却以为实时；崩溃/重启事件漏看；长下载进度卡住无法判断 | **P1** | WS 封装带指数退避重连 + `onclose` 置"实时连接断开，正在重连"横幅；重连成功后 `refresh()`；日志页用后端已有 REST `/instances/{id}/logs` 回填 |
| C-04 | 全局网络入口 | `admin/src/App.tsx:119`（`{ tab:'network', label:'全局网络', perm:'network' }`）+ `App.tsx:892`（`can(link.perm)` 过滤）+ `admin/src/api.ts:478-480`（`can` 只查 localStorage 权限数组）+ `crates/cocktail-control/src/auth.rs:145-258`（权限词表只有 `netops.view/netops.write`，**没有 `network`**） | 权限词 `network` 在后端权限体系里不存在，登录返回的 `permissions` 永不含它，因此该菜单项对 superadmin 在内的**所有角色**都被过滤掉；页面组件 `GlobalNetworkPage` 只能靠手改 hash 到达 | 全局网络页（主机网卡/流量/告警/防火墙）等于不可达，功能白做 | **P1** | 改为 `perm:'netops.view'`；并在 `can()` 里对未知权限词做 dev 期告警，避免再出现"词表对不上" |
| C-05 | 视频教程进度 | `crates/cocktail-control/src/api/handlers/tutorial_api.rs:65-86`（`list_tutorials` 恒用 `BTreeMap::new()` 构建视图→进度永远 0）、`:88-97`（`my_tutorials` 才读进度，且进度存内存 `Mutex<BTreeMap>` + 固定 key `"local"`，`admin/src/api.ts:1015` 定义了 `myTutorials` 但全仓无调用）、`TutorialsPage.tsx:27`（只用 `listTutorials`）、`:58-66`（只有 `<video>` 的 `onTimeUpdate` 上报）、`:117-124`（`embedded` 用 iframe，无任何进度上报） | 刷新页面后所有"已看/百分比"归零；控制面重启进度丢失；多用户共用同一份内存进度；B 站/YouTube 内嵌教程永远 0%，但列表仍显示"进度/已看完"徽章 | 教程观看进度是假功能，用户被 0% 反复误导 | **P1** | 列表改用 `/tutorials/mine`（或让 `/tutorials` 带当前用户进度）；进度持久化到 SQLite 并按用户隔离；内嵌视频改为"手动标记完成"或接入平台进度 |
| C-06 | 长任务遮罩 | `admin/src/BusyOverlay.tsx:60-79`（`active` 时全屏 `alertdialog`，无取消按钮、无 Esc、无焦点管理）、`admin/src/App.tsx:650-660`（`run()` 无超时、`finally` 才解除）、`crates/.../api/mod.rs:8`（上传上限 2 GiB） | 导入多个 GB 的整合包/上传世界时整页被模态遮罩锁死，不可取消、不可切页；若请求因断网挂起则遮罩永久停留；进度依赖 C-03 的 WS，WS 断则进度条卡死 | 用户只能强刷页面，且不知道操作是否已生效；弱网下体验极差 | **P1** | 遮罩加"取消/后台运行"；耗时任务改为 Job + 轮询/事件（正好复用已存在的 Job API）；为 `request` 加超时与 AbortController |
| C-07 | 未提交的关于页/品牌资产 | `git status`：`?? admin/src/AboutPage.tsx`、`VersionBadge.tsx`、`Wordmark.tsx`、`about.css`、`globals.d.ts`、`?? admin/public/licenses/`，且 `App.tsx`、`hashRoute.ts`、`LoginPage.tsx`、`SetupPage.tsx`、`vite.config.ts` 为已修改未提交；`AboutPage.tsx:58-81`（health/settings/fleet 全部 `.catch(() => undefined)`，失败即显示"—"）；`:15`（硬编码 `https://github.com/CocktailMC/Cocktail`） | 新功能整批处于未提交状态，若只提交部分文件会因 `globals.d.ts`/`about.css` 缺失直接构建失败；关于页把所有请求错误静默吞掉，权限不足/接口变更时页面看似正常实则全是"—"；`/licenses/*` 依赖 `public/licenses` 未提交 | 仓库状态不可交付；关于页提供虚假的"系统信息"观感 | **P1** | 一次提交完整品牌/关于页资产并在 CI 构建验证；关于页对关键项失败显示"读取失败（原因）"；repo 地址提取为构建常量或设置项 |
| C-08 | 外部 CDN 依赖 | `admin/index.html:22-25`（FontAwesome 从 `cdn.jsdelivr.net` 加载）、`admin/src/index.css:1`（`@import` Google Fonts）、`admin/src/brandIcons.tsx:3-4`（simple-icons `cdn.jsdelivr.net` + `ziadoua.github.io`） | 图标、字体、关于页技术栈徽章全部依赖境外 CDN；离线内网部署或国内网络下图标退化为方块、字体回退、徽章缺失，且无本地 fallback 或打包 | 自托管控制面在断网/内网环境首屏样式与图标大面积缺失 | **P2** | 字体/图标改为本地打包（已有 npm 依赖可自托管）；brandIcons 用内联 SVG 或打包 assets |
| C-09 | 提示样式 | `admin/src/App.tsx:1364-1373`（`notice` 用 `className="error-banner"` 渲染），`admin/src/App.css:1307-1319`（`.error-banner` 为红底红字 `#fef2f2/#991b1b`） | 克隆成功、备份检查结果、世界导入成功等成功/信息提示被渲染成红色错误横幅，与真正的错误 `App.tsx:1354-1363` 外观完全一致；`notice` 切页不清空 | 用户把成功当失败、或忽略真正错误；信息状态可读性差 | **P2** | 增加 `.info-banner/.success-banner`，`notice` 带 `role="status"` 与正确配色；切 tab/页面时清 notice |
| C-10 | 插件 UI 面板渲染 | `admin/src/ExtensionsPage.tsx:94-102`（`setFormState(prev => ({ ...nextForm, ...prev }))`——旧插件同名字段值覆盖新插件数据）、`:179-204`（只渲染 `boolean` 与字符串，无 number/select/textarea、无必填/格式校验）、`:209`（提交整个 `formState`，含其它插件的残留键） | 切换插件后表单显示的是上一个插件的值；提交时把无关字段一起 POST；插件声明的 `fields[].type` 基本被忽略 | 插件配置页容易改错/串数据，插件作者无法表达结构化配置 | **P2** | 切换插件时重置 `formState`（先算 next 再 set）；按 `field.type` 渲染并做必填校验；只提交本 view 声明的字段 |
| C-11 | 玩家操作 / RCON 面板 | `admin/src/App.tsx:1845-1872`（踢出/op/撤op/封禁单击即发，无确认、无成功提示，`run()` 只 `refresh()` 实例列表，不刷新玩家列表）、`RconPanel.tsx:29`+`:42-44`（`output`/`password` 状态在切换实例时不重置）、`PlayerDetailPanel.tsx:76`+`:86-88`（同样只重载 detail，不清理上一玩家的 `output`） | op/封禁这类高权限动作没有二次确认和结果回显，玩家列表保持旧数据看不出是否生效；切换实例/玩家后 RCON 历史输出串台，用户会以为是新实例回显 | 权限操作"点了不知道有没有成"；跨实例输出误导排障 | **P2** | 高危动作加确认 + `notice` 回显 + 重拉 `listPlayers`；RconPanel/PlayerDetailPanel 在 `instanceId`/`player` 变化时清空 output/password |
| C-12 | 侧栏指标可视化 | `admin/src/InstanceRail.tsx:27-35`（`fillWidth` 在无指标时按状态返回 **40%** / 12%）、`:90-101`（"TPS 火花线"柱高硬编码 `10/12/14/16/13`，与实际 TPS 无关） | 仪表条与 sparkline 是装饰性的假数据：无采样时内存条显示 40%，TPS 旁边的"柱状图"永远同一形状 | 用户从侧栏读到的容量/TPS 趋势是编造的；排障时误判"负载正常" | **P2** | 无数据时显示"无采样"而非填充；sparkline 用 `metricHistory` 真实点渲染或直接移除 |
| C-13 | 权限快照 | `admin/src/App.tsx:270-278`（`me()` 只取 username/panel_name，忽略 `me.permissions`）、`admin/src/api.ts:558-564`（`MeInfo.permissions` 存在）、`api.ts:443-480`（权限只在 `setSession` 时写 localStorage，`can()` 只读它） | 管理员改了某人角色后，对方当前会话的菜单/按钮权限不更新，直到重新登录；`observer` 可能仍看到写按钮并被 403 打回 | 权限变更不生效、或界面可见但操作必失败，产生"半可用"错觉 | **P2** | boot 时用 `me.permissions` 覆盖本地权限快照；403 时刷新 `/auth/me` 并重渲染 |
| C-14 | 全局稳定性 / 文件结构 | `admin/src/main.tsx:17-20`（直接 `createRoot(...).render(<App/>)`，全仓无 ErrorBoundary）、`admin/src/App.tsx`（2944 行、60+ `useState`、15+ `useEffect`，14 个 tab 的 JSX 全内联在 `App.tsx:1157-2927`） | 任一页面渲染抛错（如后端字段变更导致 `toFixed` on undefined）整页白屏，无兜底；所有页面共享一套巨型状态，刷新列表/切 tab 全靠手工 effect，易泄漏、难测试 | 单点数据异常导致整个控制台不可用；迭代成本高 | **P2** | 加 ErrorBoundary + 错误上报；把实例各 tab 拆成独立组件/路由视图，状态下沉到各页面 hook |
| C-15 | 中英混杂 | `App.tsx:2283`（`next {时间}`）、`NodesPage.tsx:161-168`（`est/syn/tw`）、`UsersPage.tsx:5-11`（`Owner`）与 `:146`（权限数组 `join('、')` 直接输出英文 id）、`AboutPage.tsx:125`（`Build Everything`）、`Ext/plugin` 页 `mods/plugins` 标签 | 同一界面中英文混杂，权限、节点 TCP 状态、计划任务等直接暴露内部英文枚举/缩写，无术语表 | 中文用户理解成本高，"Developer Preview"观感更重 | **P2** | 统一术语与 i18n 文案表；英文枚举在展示层映射为中文，保留原始值到 title/详情 |
| C-16 | 表单校验与结构化输入 | `CreateInstancePage.tsx:180-194`（内存 <256、端口冲突时"下一步"静默禁用，无原因提示）、`AutomationsPage.tsx:30`+`:50-54`+`:123-137`（动作是逗号魔法字符串、备用实例要手填 UUID，无实例选择器、无校验）、`App.tsx:2232-2242`（计划间隔可清空成 0，仅靠 `min` 属性）、`CommunityPage.tsx:192-217`（封禁时长自由文本） | 大量输入依赖后端 400 报错兜底，前端既无字段级提示也不阻断；自动化"动作"是 `restart,notify_qq,start:<uuid>,command:say hi` 之类自由文本，拼错只有提交后才知道 | 用户反复试错；配置错误在触发时才暴露 | **P2** | 表单逐字段校验并给出原因；自动化改为动作下拉 + 实例选择器；数字输入用受控 + 提交时校验 |
| C-17 | 分页与加载态 | `CommunityPage.tsx:68`（行为记录固定 `limit:200`，无下一页）、`:50`（封禁 `all:true` 全量）、`App.tsx:594-632`（files/worlds/plugins/backups 的 effect 无 loading 标记，失败只 setError） | 除 `AuditPage.tsx:76/203-227` 有完整分页外，其余列表要么全量渲染要么硬截断且不提示"还有更多"；加载中与空列表都渲染成空白/空态文案，用户无法区分"还没拉到"和"真的没有" | 大数据量卡顿；空态误导 | **P2** | 列表统一 `loading/empty/error` 三态 + 分页或"加载更多"；后端已有 limit/offset 的接口传参 |
| C-18 | 更新页 | `admin/src/UpdatePanel.tsx:59-67`（只有"立即检查"，无任何升级/下载动作）、`crates/.../api/mod.rs:53-54`（`/update/status` 与 `/update/assets` 并存，`admin/src` 无 `update/assets` 调用）、`UpdatePanel.tsx:80-99`（提示"有新版本可用"后仅给 GitHub 链接） | 页面能判断"有新版本"却没有任何落地路径，`update/assets` 资产列表后端能力未用；`channel=beta` 只影响检查结果，无升级语义 | 用户被提示有新版本却只能自己去 GitHub 下载，功能半截 | **P2** | 文档明确"仅检测不自动升级"，或提供资源下载/校验入口；移除未使用的 update/assets 或补齐调用 |

## 3. 前后端契约缺口清单

### 3.1 后端有、前端无（含未接线）

| 后端能力 | 证据 | 前端现状 |
|---|---|---|
| 通用 Unit CRUD / activate / deactivate / actions / 模板 / driver 清单 | `crates/cocktail-control/src/api/mod.rs:13-46` | 无 `api.ts` 方法、无页面、无导航（全目录 grep 零命中） |
| Job 列表 / 详情 / 取消 | `api/mod.rs:47-52` | 无任何消费；Job 平台对外不可见（P7） |
| 实例历史日志 REST | `api/mod.rs:116`（`GET /instances/{id}/logs`） | 前端只用 WS，断线无回填（见 C-03） |
| 更新资产列表 | `api/mod.rs:54`（`/update/assets`） | 未使用（见 C-18） |
| 拉取 Docker 镜像 | `api/mod.rs:332`（`/docker/images/pull`） | 未使用；创建页只能从已存在镜像里 datalist 选 |
| Spiget 图标代理 | `api/mod.rs:216-218`（`/spiget/resources/{rid}/icon`） | 未使用；插件商店直接用外部 `icon_url` |
| 当前用户教程进度 | `api/mod.rs:74`（`/tutorials/mine`） | `api.ts:1015` 有定义但无调用（见 C-05） |
| RBAC 扩展体系（自定义角色/用户组/临时授权/API Key/设备会话/密码策略） | `crates/cocktail-control/src/rbac.rs:1-1100`（完整实现 + 单测） | 全仓 grep 仅 `rbac.rs` 自引用，既没有 API 路由也没有 UI；前端只有 `UsersPage.tsx:5-11` 五个硬编码角色 |
| 实例单条读取 | `api/mod.rs:96-101` | 未用（可接受，列表已覆盖） |

### 3.2 前端调后端不存在 / 不匹配

- 按 `admin/src/api.ts` 方法逐条对照 `api/mod.rs`，**未发现调用不存在的端点**；字段抽查（`HealthInfo`、`PanelSettings`、`FleetSummary`）与 handler 序列化结构一致。
- 语义层不匹配（不是 404，是"调用正确但结果无用"）：
  - `GET /tutorials` 恒返回空进度，前端却把它当"我的进度"渲染（C-05）。
  - `/update/status` 只读检测，UI 当作可升级入口（C-18）。
  - Unit/Job 的写权限沿用 `settings`（`lib.rs:671-686`），若补 UI，`observer` 之外的权限语义需要重新设计。
- 待确认：`api.ts:1490-1497` 的 `worldDownload` 走 fetch + blob，而 `api.ts:1485-1489` 还留着带 `?token=` 的 `worldDownloadUrl`（未被调用）；token 进 URL 属安全问题，交由 D 区合并结论。

## 4. 备注

- 移动端/窄屏：`shell.css:798`、`App.css:42/1347/1357/1752/2158`、`polish.css:73-82` 已有多档 media query，未发现明显断裂，故不作为发现项；建议真机抽查侧栏折叠后的表格横向滚动。
- a11y：有 `role/aria-*` 与 `prefers-reduced-motion`（`polish.css:22`），但模态遮罩无焦点陷阱（C-06）、数据表缺 `scope`，属 P2 细节，不单列。
- `App.tsx` 的 WS 消息里 `msg.type === 'log'` 直接 return、`catch {}` 空吞（`:343`、`:416-418`、`:486-488`），与 C-03 同源，修复重连时一并加日志。
