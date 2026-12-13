# Cocktail Manager · Logo 三个新方向（待用户选择）

**日期**：2026-12-13
**状态**：🟡 **等待用户选择**（本目录不修改任何现有资产；选定后由 lead 统一替换）
**设计依据**：`brand-spec.md`（同目录）· 已批准视觉方向 `design/webui/direction-approved.md`（Pelican 实例轨）

---

## 一、方向一览

| # | 方向 | 逻辑 | 一句话气质 | 优势 | 风险 | 适用场景 |
|---|---|---|---|---|---|---|
| 01 | **精修杯形**<br>`01-refined-glass` | 忠于马天尼杯血统：45° 杯壁、统一 52 描边、青柠轮片（绿皮 + 白瓤圈 + 3 条径向分隔线）坐杯沿，补圆角与光学修正 | 「还是那只杯，但终于画准了」 | 延续识别、最稳重；16/32px 是完整杯形；落地零教育成本 | 最保守，差异只在工艺；「更产品化」回应有限 | 主品牌 mark、管理端顶栏、README/发行页；**过渡最安全** |
| 02 | **字母标 C·点**<br>`02-monogram-app` | app-icon 字标：232 圆角 tile + C 字（笔画 132、开口 90°＝杯夹角）+ 青柠点补在环中线 | 「一枚能装进口袋的 Cocktail」 | 16px 最稳（字母轮廓优先）；PWA/商店/头像小尺寸首选 | 弱化「杯子」具象，首眼可能只读到 C | app icon、favicon、移动端、PWA、社交头像；与横向字标成对 |
| 03 | **抽象液态符号**<br>`03-liquid-symbol` | 去具象：俯视杯口——杯沿环 r372 + 液面圆盘 r304 + 青柠楔 r112 切线压环 | 「一杯酒，从正上方看」 | 最现代、最独特；强图形记忆点，不撞通用酒杯 icon | 识别成本最高，16px 可能先读成圆环/圆点 | 官网/发行页 hero、周边、动效；**不建议**单独做 16px favicon |

**16 / 32px 可辨识性（已按 1024→16 实际渲染核对）**

- 01：16px 仍是完整杯形（杯体+杯梗+杯脚），青柠轮片缩为一个绿点，**可辨**。
- 02：16px C 字轮廓清晰、青柠点约 1.2px 保留，**最可辨**。
- 03：16px 只剩液面圆盘与细环、青柠楔消失，**只能辨「圆」不能辨「杯」**——这是方向 3 的已知代价。

---

## 二、文件索引

| 文件 | 说明 |
|---|---|
| `brand-spec.md` | 项目级品牌事实：色板 hex / 字体 / 旧 logo 问题 / 禁区 / 尺寸与清空区 / 三处资产不一致 |
| `01-refined-glass.html` · `.svg` · `-dark.svg` | 方向 01 展示稿 + 矢量源（亮底 / 暗底） |
| `02-monogram-app.html` · `.svg` · `-dark.svg` | 方向 02 展示稿 + 矢量源（亮底 tile / 暗底 tile） |
| `03-liquid-symbol.html` · `.svg` · `-dark.svg` | 方向 03 展示稿 + 矢量源（亮底 / 暗底） |
| `README.md` | 本文件 |
| `direction-approved.md` | 选择记录（当前=待用户选择） |
| **PNG（`renders/`）** | `renders/` 下：`01-refined-glass.png`、`02-monogram-app.png`、`03-liquid-symbol.png`（整页 1600×1500，另有 `-page.png` 同名副本）、`NN-…-icon-1024.png` / `-512.png`；16/32px 放大证明 `size-proof.png`；渲染脚本 `render_logo.py`、`size_proof.py` |

> **为什么 PNG 由 Pillow 渲染**：本会话沙箱禁 Chrome/Edge headless（命名管道被禁），且子进程无法写 `design/` 子目录；PNG 由 **Pillow 3× 超采样**按 HTML 同一构图绘制（真实渲染，非占位），由 lead 移入本目录 `renders/`。HTML 里图片引用保留与 `renders/` 的相对路径；浏览器本地打开可显示。

每个方向的展示稿都包含：mark 单独（暗底 / 亮底）、1024/512/192/64/32/16 尺寸阶梯、横向锁定（54/34/22px 三档）、管理端 56px 顶栏模拟、About hero 模拟、方向说明与色板、整页渲染图。

---

## 三、设计依据摘要（完整见 `brand-spec.md`）

- **只用品牌色**：奶油 `#FCF0D8/#F0E4C0`、冰蓝 `#B4D8F0`、青柠 `#6CC054/深边 #24780C`、深墨 `#0A0A0A`、海军 `#0F4C81`、薄荷 `#3DCF8E`。无紫渐变 / 无通用霓虹 / 无 emoji / 无 SaaS 蓝紫。
- **1024 网格**：8 倍数落点、统一描边、圆角与光学修正；描边 ≥52/1024（≈0.8px @16px）。
- **双版本**：暗底（结构冰蓝、液体奶油）/ 亮底（结构海军、液体奶油深），同一几何只换 token。
- **旧 logo 问题**：位图无矢量源；`logo.png` 杯子只占画布顶部约 45%、`object-fit: cover` 的 34px tile 会裁掉杯脚；细描边 16px 消失；青柠白缝像素脏；无暗底版。
- **三处资产不一致**（brand-spec §4.1）：VersionBadge 天蓝/霓虹绿；favicon.svg 造型像 RA/CR 且 `index.html` 实际用 `/logo.png`；`theme-color`/manifest 仍是 `#0d1117` + manifest 中文乱码——安装新 logo 时需一并修。

---

## 四、如何替换安装（未来步骤，需用户选定后执行）

> 本轮**不动**以下任何文件；以下为选定后的清单，供 lead 执行。

1. **确定主方向**：推荐 02 做 icon 源 + 01 做品牌 mark（组合方案见第五节）；若只选一个，见推荐顺序。
2. **写入 SVG 母版**（1024 viewBox）：
   - `admin/public/favicon.svg` ← 统一为选定方向的 icon 源（矢量、32 viewBox 由 1024 缩）
   - 新增 `admin/public/logo.svg`（暗底版）/ `logo-light.svg`（亮底版）
   - `design/webui/assets/logo-glass.png`、`design/edge-scroll/assets/logo-glass.png` 若被引用则同步替换（先确认无其他引用再动）
3. **管理端接线**：
   - `admin/src/Wordmark.tsx`：字标几何换成选定方向（或保留排字 + 新 mark 组合）
   - `admin/src/brandIcons.tsx` 的 `PROJECT_LOGO` 指向新 icon
   - `admin/index.html`：`<link rel="icon">` 统一指向 `favicon.svg`（当前实际用 `/logo.png`）；`theme-color` 改 `#0A0A0A`
   - `manifest.webmanifest`：`background_color` / `theme_color` 改 `#0A0A0A`（或亮色场景 `#F6EFE0`）；**同时按 UTF-8 重写中文 description 修乱码**
   - `sw.js`：同步缓存清单 / 颜色（4 处一起改，避免 theme-color 与 manifest 不一致）
   - `admin/src/VersionBadge.tsx`：`#38BDF8/#0284C7/#4ADE80` → `#B4D8F0/#0F4C81/#3DCF8E`（或至少霓虹绿 → `#6CC054`）
4. **PNG 导出**：1024/512/192/64/32/16 由 SVG 精确渲染；favicon 用 16/32/48；PWA maskable 用 512（安全区 80%）。
5. **回归**：深色顶栏 / 浅色 About / favicon 16px / PWA 安装、`theme-color` 与 `manifest` 一致、无紫渐变/霓虹残留。

---

## 五、推荐顺序

1. **首选 02（字母标）**：满足「16px 可辨 + app-icon 型 + 更产品化」；作为 favicon/PWA 源最稳，横向字标可用 01 的杯形补品牌语境。
2. **组合方案（最推荐）**：**02 做 icon 源 + 01 做品牌 mark**——小尺寸用 C·点，大尺寸/文档/页头用精修杯形；两者共享同一套 token 与几何语言，不打架。
3. **次选 01（精修杯形）**：若用户最在意「延续现有 logo 血统」，01 单独替换即可，风险最低。
4. **03（抽象符号）**：只建议用于 hero/周边/动效，不建议单独承担 favicon 与顶栏小尺寸。

---

## 六、已知限制（诚实说明）

- 本会话沙箱无法运行 Chrome/Edge headless（`mojo platform_channel` / 命名管道被禁），整页 PNG 改由 Pillow 3× 超采样按 HTML 同一构图渲染，并逐一 `read_image` 自检（暗底/亮底/16px/无裁切）。渲染脚本见 `renders/render_logo.py`、`renders/size_proof.py`。
- 本机未安装 IBM Plex（无外网），HTML 字标为 **IBM Plex Sans 排版占位**（回退 Segoe UI）；正式安装时需用 Plex 并转曲。
- 三方向 PNG 的尺寸阶梯里 1024/512 以缩略显示并已标注「缩略」，其余 192/64/32/16 为实际像素。

---

## 七、等待用户选择

> **请从 01 精修杯形 / 02 字母标 C·点 / 03 抽象液态符号 中选择一个（或指定组合，如「02 icon + 01 mark」）。**
> 用户选定后，由 lead 在本文件同目录的 `direction-approved.md` 补记选择原话，再执行第四节替换安装。
> 本轮仅产出方向稿，未修改任何现有资产。
