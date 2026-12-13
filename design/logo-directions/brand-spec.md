# Cocktail Manager · 品牌事实与 Logo 设计依据

**核验日期**：2026-12-13
**核验范围**：`logo.png`、`logo.ai`、`admin/public/favicon.svg`、`admin/public/logo.png`、`admin/src/Wordmark.tsx`、`admin/src/VersionBadge.tsx`、`admin/src/index.css`、`admin/src/App.css`、`admin/index.html`、`manifest.webmanifest`、`design/webui/brand-spec.md`、`design/edge-scroll/brand-spec.md`、`design/webui/direction-approved.md`。
**约束**：本目录只做「3 个方向供选择」，不修改任何现有资产；选定后由 lead 统一替换。

---

## 1. 产品与气质

- **产品**：Cocktail Manager —— 面向 Minecraft 服主/运维的实例管理工具（创建、启动、热接管、控制台、网络、备份、插件源）。
- **不是**：酒吧菜单、通用 DevOps SaaS、Azure/Pterodactyl 换皮。
- **气质关键词**：吧台、装瓶、流动 vs 凝固、可追溯（sha / vintage / channel）、热接管。
- **已批准的产品视觉方向**：`design/webui/design-demos/02-pelican-rail.html`（实例轨 + 控制台主舞台，暗场 + 奶油纸面），logo 必须能放进该页面的顶栏（`--void #0A0A0A` 身份条）与浅色 About hero。

---

## 2. 色板（唯一合法色源）

| 角色 | Hex | 允许用途 | 占比建议 |
|---|---|---|---|
| 酒液奶油 | `#FCF0D8` | mark 主面、暗底文字、纸面 | 大面积 |
| 奶油深 | `#F0E4C0` | 亮底时的液体填充、纸面分层 | 中 |
| 杯梗冰蓝 | `#B4D8F0` | 玻璃结构、暗底描边、分隔 | 中 |
| 青柠 | `#6CC054` | **唯一高饱和点睛**（青柠/状态「活」） | ≤10% |
| 青柠深边 | `#24780C` | 亮底上的青柠描边/文字 | 小 |
| 虚空底 | `#0A0A0A` | 暗底画布、暗色 tile | 大（暗场景） |
| 管理端海军 | `#0F4C81` | 亮底结构描边、Admin primary | 中（亮场景） |
| 薄荷 | `#3DCF8E` | 极小面积状态点睛 | ≤3% |
| 纸面 | `#F6EFE0` | 亮底画布 | 大 |
| 深墨文字 | `#1A222C` | 亮底正文 | 大 |
| 管理端 chrome | `#1A222C` / `#15202B` | 顶栏/页脚 | 中 |

**硬禁区**：紫渐变、通用霓虹（青/紫 glow）、SaaS 蓝紫 `#6366F1` 类、用位图套 CSS 滤镜冒充 logo、emoji、`#0D1117` + 通用青霓虹的 GitHub-dark 偷懒组合、文字直接压在有彩背景上造成 <4.5:1 对比。
**语义色**（`--danger #EF4444`、`--warning #B45309`）只做状态，不进 logo。

---

## 3. 字体

- 产品现有：`IBM Plex Sans`（拉丁正文）、`Noto Sans SC`（中文）、`IBM Plex Mono`（版本号/端口/控制台/channel）。
- 新 logo 字标建议：**IBM Plex Sans SemiBold** 大写/首字母大写锁定，字距收紧（-0.02em）；小字「MANAGER」用 **IBM Plex Mono Medium** 全大写 + 0.14em 字距。
- 不引入 Inter/Roboto/Arial/system-ui 作为 display；中文必须落 Noto Sans SC。
- 本机未安装 IBM Plex（无外网），本目录展示稿的拉丁字标在截图里以 Segoe UI/Bahnschrift 近似呈现；**正式资产落地时应使用 IBM Plex Sans 并转曲**。

---

## 4. 现有 logo 的问题（新方向必须解决）

1. **位图、无矢量源**：`logo.png` 628×1245、`admin/public/logo.png` 位图；旧 `logo.ai` 不在运行时资产链里。16/32px 只能靠降采样，边缘糊。
2. **画布浪费**：`logo.png` 的杯子只占画布顶部约 45%，下方大段透明；`object-fit: cover` 的 34px tile 里会被裁掉杯脚。
3. **结构扁平、粗细失控**：杯壁/杯梗是等宽细描边（约占宽 2.5%），1024 尺度下换算到 16px 不足 0.4px，favicon 直接消失。
4. **像素脏**：青柠片用多段白缝 + 深绿描边，缩放后出现锯齿与「白毛边」；杯口与液体边缘对齐不干净。
5. **无光学修正**：无统一网格、无圆角/描边规则，杯脚偏右、视觉重心下坠。
6. **没有暗底版本**：深色顶栏（`#0A0A0A`）里只能靠原图半透明，颜色发灰。
7. **icon 源不统一**：见下节。

### 4.1 三处资产不一致（本轮实测，纳入验收）

| # | 现状 | 问题 | 建议 |
|---|---|---|---|
| 1 | `admin/src/VersionBadge.tsx` 用 `#38BDF8` / `#0284C7` / `#4ADE80` | 通用天蓝 + 霓虹绿，与 brand-spec 的「禁通用科技蓝/霓虹」冲突；About hero 里与 Wordmark 并排、视觉不统一 | 换成 `#B4D8F0`（冰蓝）/`#0F4C81`（海军）/`#3DCF8E`（薄荷），或至少把 neon 绿改 `#6CC054`；新 logo 选定后一并纳入 token |
| 2 | `admin/public/favicon.svg` 是深底薄荷字母（造型更像 "RA"/"CR"，不是 brand-spec 写的 "CM"）；`admin/index.html` 实际引 `/logo.png` | 两套 icon 源，favicon.svg 根本没被引用 | 统一为**一套 SVG icon**：`favicon.svg`（矢量、32 viewBox）为主，PNG 只做 fallback；`brandIcons.tsx` 的 `PROJECT_LOGO` 同步指向同一 mark |
| 3 | `admin/index.html` 的 `theme-color` 与 `manifest.webmanifest` 的 `background_color/theme_color` 均为 `#0d1117` | GitHub-dark 偷懒解，brand-spec 明令禁止 | 改为品牌值：`theme-color: #0A0A0A`、`background_color: #0A0A0A`、`theme_color: #0A0A0A`（亮色场景可选 `#F6EFE0`）；同步 4 处：`index.html`、`manifest.webmanifest`、`sw.js`、`admin/src/brandIcons.tsx` 的 `PROJECT_LOGO` |
| 4 | `manifest.webmanifest` 中文 description 乱码（mojibake） | 安装时标题/描述不可读 | 安装新 logo 时一并按 UTF-8 重写 manifest 文案 |

---

## 5. 尺寸 / 网格 / 清空区规范（本目录三方向共同遵守）

- **母版网格**：1024×1024 viewBox；所有坐标落 8 的倍数；描边统一 52（A）/ 132（B 字母笔画）/ 48（C 杯沿）。
- **最小可辨识描边**：≥64/1024 ≈ 1px @16px；本方向 A 取 52（0.8px @16），靠面块保证轮廓。
- **导出尺寸**：1024（母版）、512（PWA maskable）、192（Android/Apple touch）、64、32、16（favicon）。
- **横向锁定**：icon 高 = 字标 cap-height 的 1.35 倍；icon 与字标间距 = icon 宽的 0.28；字标基线距 icon 底 0.06。
- **清空区**：mark 四周至少留 **mark 宽度的 25%**；lockup 四周至少留 icon 宽的 50%。
- **最小使用尺寸**：mark 独立 16px；横向锁定整宽 ≥120px；小于 24px 时禁用 lime 细节（保留青柠点即可）。
- **暗底规则**：结构 = 冰蓝 `#B4D8F0`，液体 = 奶油 `#FCF0D8`，青柠 = `#6CC054`。
- **亮底规则**：结构 = 海军 `#0F4C81`，液体 = `#F0E4C0`，青柠 = `#6CC054`（需要深边时 `#24780C`）。
