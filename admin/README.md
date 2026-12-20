# Cocktail 管理端（admin/）

`admin/` 是 Cocktail Manager 的 Web 管理端：一个 React 单页应用，由控制面 `cocktail-control` 作为静态站点托管。它不直接访问数据库或系统，所有操作都通过 `/api/v1/*` 与 WebSocket 完成，认证凭据由控制面下发。

- 技术栈：React 19 + TypeScript 6 + Vite 8；样式为手写 CSS（无 UI 框架）；图标来自 Font Awesome 4.7（`index.html` 中从 jsdelivr CDN 引入）。
- 无路由库、无状态管理库：路由是手写 hash 路由（`src/hashRoute.ts`），页面状态集中在 `App.tsx`。
- 构建产物为纯静态文件，输出到 `admin/dist/`。

## 脚本

```bash
cd admin
npm ci            # 或 npm install；CI 使用 npm ci
npm run dev       # Vite dev server，默认 http://127.0.0.1:5173
npm run build     # tsc -b && vite build → dist/
npm run preview   # vite preview，预览构建产物
npm run lint      # oxlint（无 eslint 配置）
npm test          # Node.js 22.12+，运行管理端回归测试
```

| 脚本 | 实际命令 | 说明 |
|:---|:---|:---|
| `dev` | `vite` | 开发服务器，不做类型检查 |
| `build` | `tsc -b && vite build` | 先类型检查再打包，任一失败即中断 |
| `preview` | `vite preview` | 本地静态预览 |
| `lint` | `oxlint` | 规则见 `.oxlintrc.json`（react / typescript / oxc 插件） |

Node.js 版本按 CI 与 `README` 使用 22。

## 开发代理与构建注入（vite.config.ts）

- `server.port = 5173`。
- 代理 `/api` → `http://127.0.0.1:11011`，`changeOrigin: true`，并开启 `ws: true` 以支持 WebSocket；`timeout` 与 `proxyTimeout` 均为 600000 ms。
- 构建期注入两个全局常量（声明在 `src/globals.d.ts`）：
  - `__APP_VERSION__`：来自 `package.json` 的 `version`（当前与 workspace 一致的 `26.4.9-BT-D-02`）。About 页用 `productVersion()` 把它显示成产品版本 `26Q4.09.BT-D.02`，不直接展示未格式化的 semver；控制面版本以 `/api/v1/health` 返回的 `26Q4.09.BT-D.02` 为准。
  - `__BUILD_TAG__`：`git describe --tags --always` 的结果；在非 git 环境（源码包、浅克隆）下为空字符串。

因此开发时只需要启动控制面（`cargo run -p cocktail-control`）和 `npm run dev`；同源限制由代理规避。

## 版本展示与 AT 发布

- 当前工作树 semver 为 `26.4.9-BT-D-02`（`Cargo.toml` / `Cargo.lock` / `admin/package.json` / `admin/package-lock.json` 同步），对应产品版本 `26Q4.09.BT-D.02`、release `26Q4`。`/api/v1/health` 由控制面把 semver 规范为产品版本；About 页控制面直接展示 health 的 `version`，管理端把 `__APP_VERSION__` 经 `productVersion()` 规范后再展示。
- 人工阶段（非 DT，含 AT-D）的 Release 正文必须来自 `docs/releases/<产品版本>.md`（首行 H1，含 `## Changes`、`## Known issues`、`## Upgrade notes`）。`scripts/release/cocktail_release.py plan` 会校验，缺失或章节不全直接失败；DT 自动发布没有该文件时继续使用自动生成说明。契约、夹具与命令见 [scripts/release/README.md](../scripts/release/README.md)。

## 目录结构

```
admin/
  index.html            # 入口 HTML：manifest、图标、Font Awesome CDN
  vite.config.ts        # 端口、/api 代理、版本注入
  package.json          # 脚本与依赖（版本与 workspace 同步）
  .oxlintrc.json        # oxlint 配置
  public/               # 原样拷贝的静态资源：logo/favicon/图标/manifest/sw.js/licenses/tutorials
  src/
    main.tsx            # createRoot + StrictMode + ErrorBoundary；生产环境注册 service worker
    App.tsx             # 主组件（3000+ 行）：状态、数据加载、页面切换与大部分页面内联渲染
    api.ts              # API 客户端：fetch 封装、CSRF、认证状态、类型定义
    hashRoute.ts        # hash 路由解析与写入（parseHash / writeHash）
    useLiveSocket.ts    # 带指数退避重连与 onReconnect 回填的只读 WebSocket Hook
    confirm.ts          # confirmDanger：危险操作二次确认
    cores.ts            # 可安装核心/Java 版本与 loader 元数据
    eulaText.ts         # EULA 文本
    globals.d.ts        # __APP_VERSION__ / __BUILD_TAG__ 声明
    *.css               # index/App/shell/pages/polish/motion/about 等分文件样式
    各 Page/Panel 组件   # 见下方页面清单
```

## 页面清单

入口分三类：登录/初始化、实例详情、平台级页面（hash 路由 `#/<home-tab>`、`#/instances/<id>/<tab>`、`#/create`、`#/eula/<id>`、`#/plugins/<id>`）。

### 实例详情（`#/instances/<id>/<tab>`）

| 页签 | 组件/来源 | 权限词 |
|:---|:---|:---|
| 仪表盘 | `DashPane.tsx` | 无需额外权限 |
| 控制台 | `InstanceConsole.tsx`（启停、实时日志、命令输入） | 查看日志用 `view`，启停用 `start` / `stop`，发送命令用 `console` |
| 玩家 | `App.tsx` 内联 + `PlayerDetailPanel.tsx` | 玩家列表 view；操作按 `players.*` |
| 网络 | `NetworkPage.tsx` | view |
| 维护 | `InstanceControl.tsx`、`RconPanel.tsx`（启动检查、版本比对、远程命令、克隆和删除） | `start` / `stop` / `settings` / `rcon` / `rcon.setup` |
| 自动化 | `AutomationsPage.tsx` | `automations` |
| 服务端配置 | `PropertiesPanel.tsx` | `settings` |
| 插件/模组 | `PluginStore.tsx` | `plugins` |
| 文件 | `App.tsx` 内联 | `files` |
| 世界 | `App.tsx` 内联（含世界重置、导入导出） | `backups` |
| 备份 | `App.tsx` 内联 | `backups` |
| 计划任务 | `App.tsx` 内联 | `automations` |
| 版本 / 导入 | `App.tsx` 内联 | `plugins` |
| 系统设置 | `App.tsx`、`SpecYamlPanel.tsx`（启动方式、备份计划、YAML 配置等） | `settings` |

### 平台级页面（`#/<home-tab>`）

| 页面 | 组件 | 权限词 |
|:---|:---|:---|
| 机群总览 | `HomePage.tsx`（含 `InstanceRail.tsx` 侧栏） | 无 |
| 全局网络 | `GlobalNetworkPage.tsx` + `NetOpsPanel.tsx` | `netops.view` |
| 事件中心 | `EventFeed.tsx` | 无 |
| 用户权限 | `UsersPage.tsx` | `users` |
| 服务器设置 | `HomeSettings.tsx` | `settings` |
| 节点 / Agent | `NodesPage.tsx` | `nodes` |
| Units / Job | `UnitsPage.tsx` | 无（后端按 view/settings 鉴权） |
| 扩展中心 | `ExtensionsPage.tsx` | `settings` |
| 审计日志 | `AuditPage.tsx` | `settings` |
| 视频教程 | `TutorialsPage.tsx` | 无 |
| 封禁与工单 | `CommunityPage.tsx` | `players` |
| 排行榜 | `LeaderboardPage.tsx` | `players` |
| 关于 Cocktail | `AboutPage.tsx` + `VersionBadge.tsx` / `Wordmark.tsx` | 无 |
| 更新 / Java 运行时 | `UpdatePanel.tsx`、`JavaRuntimePanel.tsx`、`EnvBrandBar.tsx` | 嵌入“服务器设置”页，非独立路由 |

其他入口与组件：`LoginPage.tsx`（登录）、`SetupPage.tsx`（首次初始化）、`CreateInstancePage.tsx`（创建实例）、`EulaPage.tsx`（EULA）、`TwoFactorPanel.tsx`（2FA）、`JavaRuntimePanel.tsx`（JRE）、`RconPanel.tsx`（RCON）、`BusyOverlay.tsx`（短时操作遮罩）、`EnvBrandBar.tsx`（环境标识条）。

## 任务中心

机群侧栏支持按名称、ID、节点、端口、核心、分组和标签搜索。用空格组合条件，例如 `west 25565`。选择“有任务”可只看正在执行任务的实例，清除筛选不会切换当前实例。

在任务中心点击“只看当前实例”，可按实例 ID 查看关联记录，包括涉及该实例的批量任务。同名实例互不混淆。切换工作台实例后，筛选仍锁定原实例，点击“取消筛选”恢复全部范围。未关联实例的传输进度只在未筛选的“全部”列表展示。

顶栏的“任务中心”和机群侧栏左下角的任务摘要打开同一个面板。可按实例、节点、操作或 Job ID 搜索，筛选进行中、异常和已结束的记录。展开任务查看执行事件、错误、尝试次数和截止时间，按 Esc 收起。切换实例不打断请求。

- 拥有 `view` 权限时读取最近 100 条 Job。满页时额外查询最多 200 条运行中的 Job，避免长备份被新记录挤出。任务中心与 Units 页共用查询。只有具备 `settings` 权限的用户才能请求取消后端 Job。请求取消不会撤销已完成的操作。
- 实例启停、重启、创建备份以及 Unit 启停会发送独立的 `Idempotency-Key`，与返回的 Job 关联。服务端已记录的任务可以在刷新后重新查看。实例操作只限制目标实例相关按钮，其他实例仍可操作。
- 恢复备份、上传、核心和插件安装等未提供 Job ID 的请求由当前页面跟踪。操作完成前请保持页面打开。批量操作的汇总保留在本页，部分失败会列出失败对象。下载进度按传输 ID 分开显示，不根据当前选中的实例猜测归属。
- 初次连接、登录、保存等短时操作仍显示遮罩。删除、恢复及请求取消仍需确认。

在 `admin/` 使用 Node.js 22.12+ 运行 `npm test` 验证任务合并、启动参数、会话切换和离线缓存等行为。

## 构建产物与 `COCKTAIL_WEB_ROOT`

- `npm run build` 输出 `admin/dist/`，其中 `index.html` 引用 `/logo.png`、`/manifest.webmanifest`、`/sw.js` 等 `public/` 资源。
- 控制面按以下顺序解析静态目录：`COCKTAIL_WEB_ROOT` → `./web` → `admin/dist` → 可执行文件同目录。开发时通常不用设置；生产或自定义部署时指向 `admin/dist` 或安装包内的 `web/`。
- `main.tsx` 只在生产构建、安全上下文（HTTPS/localhost）下注册 service worker。

## 注意事项

- 登录和初始化后保存权限快照。重新加载页面时，管理端通过 `/auth/me` 更新快照，角色变更后刷新页面即可更新菜单。
- 浏览器依赖同源 HttpOnly Cookie `cocktail_token`。前端不保存登录响应中的会话令牌。CSRF 令牌、权限快照、过期时间与登录标记仍保存在 localStorage。
- 写请求自动附加 `X-Cocktail-CSRF`。文件下载、世界下载和 WebSocket 握手使用同源 Cookie，URL 不附带令牌。反向代理需透传 Cookie 和 Set-Cookie。
- 如果退出失败，界面会提示重试。在服务端确认撤销会话前，请勿将浏览器交给他人。
- **外部依赖**：Font Awesome 从 jsdelivr CDN 加载，离线部署时图标会退化（未复核降级表现）。
- **代码集中**：`App.tsx` 是 3000+ 行巨型组件，新增页面优先拆独立文件；`main.tsx` 已有 ErrorBoundary，但页面级错误仍靠 `onError` 回调。
- 不要手工编辑 `dist/`；该目录由构建生成，且构建脚本会整体覆盖。

相关文档：[根 README](../README.md) · [开发指南](../docs/development.md) · [架构](../docs/architecture.md) · [API](../docs/api.md)。
## 启动与故障处理

先按[开发指南](../docs/development.md)启动控制面，再运行下方开发脚本。浏览器访问 <http://127.0.0.1:5173>，Vite 将 API 和 WebSocket 请求转给本机控制面。

| 场景 | 页面行为 | 代码入口 |
|---|---|---|
| 健康检查通过且需要初始化 | 选择数据库、检测连接、设置面板名称并创建管理员 | [SetupPage.tsx](src/SetupPage.tsx) |
| 健康接口返回 `degraded` | 显示离线页，保留会话 | [App.tsx](src/App.tsx) |
| 接口返回 401 | 清理会话并回到登录页 | [api.ts](src/api.ts) |
| 日志或事件连接中断 | 按退避间隔重连，日志由服务端重放，事件连接恢复后刷新数据 | [useLiveSocket.ts](src/useLiveSocket.ts) |
| 切换扩展 | 清空旧表单、草稿和提示，忽略过期的读取结果 | [ExtensionsPage.tsx](src/ExtensionsPage.tsx) |

开发新页面时，`scheduleLoad` 的返回值可以用作 effect 清理函数。它能取消尚未启动的首次加载和后续定时器。已经发出的请求仍需在写回前检查当前实例或请求序号。
