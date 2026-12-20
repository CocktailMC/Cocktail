# Cocktail 发版脚本

规则在 [`rules.toml`](rules.toml)。版本字符串的定义在 [CocktailMC/docs 的 versioning.md](https://github.com/CocktailMC/docs/blob/main/versioning.md)。

当前工作树版本：产品版本 **`26Q4.09.BT-D.01`**，对应 Cargo/npm semver **`26.4.9-BT-D-01`**。上一公开 tag 是 `v26Q4.08.AT.03`，本轮更新为 `26Q4.09.BT-D.01`（BT-D 开发者稳定性测试）。

## 版本字符串与 semver 映射

| 位置 | 形态 | 当前值 |
|:---|:---|:---|
| 产品版本 / Git tag / 制品基名 | `YYQn.MAJOR.STAGE.MINOR` | `26Q4.09.BT-D.01` / `v26Q4.09.BT-D.01` |
| Cargo / npm semver | `YY.Q.MAJOR-STAGE-MINOR` | `26.4.9-BT-D-01` |
| 构建号（仅 CI 产物） | `+B<run_number>` | `26Q4.09.BT-D.01+B1842` |

- `Cargo.toml` 的 workspace version、`Cargo.lock` 的工作区成员、`admin/package.json` 与 `admin/package-lock.json` 根版本统一使用 semver `26.4.9-BT-D-01`。
- Cargo 不接受 `26Q4.09.BT-D.01`（不是 semver），也不接受数字字段带前导零的 `26.04.08`，所以用 `26.4.9-BT-D-01`：`major` 去零填，阶段和小版本放进 prerelease 标识符（`AT-01` 含字母，`01` 补零合法）。`cargo metadata` 已确认接受该版本。
- `to_semver` 把产品版本规范成 `YY.Q.MAJOR-STAGE-MINOR`，带 build 时追加 `+Bxxxx`；阶段和小版本都不会丢。
- `/api/v1/health` 与产品展示把 semver 规范回产品版本：`26.4.9-BT-D-01(+B1842)` → `version=26Q4.09.BT-D.01`、`release=26Q4`。旧格式 `26.4.11-DP` 仍可解析为 `26Q4.11.DP`。
- 发布流水线在打包前调用 `set-version`，把 plan 算出的 semver（含本次构建号）写入 `Cargo.toml`、`Cargo.lock`、`admin/package.json`、`admin/package-lock.json`；提交进仓库的工作树版本不带构建号。Git tag 永远不带构建号。

## 自动 DT

推到 `main` 时，[`.github/workflows/dt-release.yml`](../../.github/workflows/dt-release.yml) 会先跑检查，再执行：

```bash
python3 scripts/release/cocktail_release.py plan --mode auto --build-id "$GITHUB_RUN_NUMBER"
```

发布条件：

- 自最近一个规范 tag 之后，有至少 2 个计入的合并 PR。
- 计入：改了控制面、管理端、插件或打包。
- 不计入：改动文件全部是 Markdown、`design/`、`docs/`、`.github/`、`logo.png`、`logo.ai`。
- 不计入：带 `release:skip` 或 `dt:skip` 标签。
- Rust fmt、clippy、`cocktail-control` 测试、四个 WASM 插件、管理端 lint 和 build 都通过。

一次流水线最多发一个 DT。tag 形如 `v26Q4.08.DT.01`，文件名才带 `+B12`。已有 tag 不会被覆盖。

自动 DT 没有 `docs/releases/` 说明文件时，继续使用脚本自动生成的 Release 正文（版本、构建号、提交、计入的 PR）。如果为某个 DT 版本提交了说明文件，则优先使用该文件，并同样按下面的结构校验。

## 人工阶段

DP、AT-D、AT、BT-D、BT、RC-D、RC、GA、HF、LTS 不会因为 PR 数量自动升级。在 Actions 里手动运行 **DT release**，`confirm` 填 `release`。

- `bump=major`：本季度主版本加一，小版本用输入的 `minor`。
- `bump=minor`：沿用该阶段当前主版本，小版本加一。本季度还没有这个阶段时会失败。
- 进入 AT-D 的首次人工发布示例：`stage=AT-D`、`bump=major`、`minor=01`，在 `v26Q4.07.DT.01` 之后得到 `26Q4.08.AT-D.01`。

### 发布说明（人工阶段强制）

人工阶段（非 DT）的 Release 正文来自仓库中按产品版本号定位的说明文件：

```text
docs/releases/<产品版本>.md
例如 docs/releases/26Q4.08.AT-D.01.md
```

- **整个文件原样作为 GitHub Release 正文**（去掉首尾多余空行），不截取章节、不自动追加版本/构建头；tag 与标题仍由 plan 生成。
- 文件必须满足：
  - 第一个非空行是一级标题，例如 `# Cocktail Manager 26Q4.08.AT-D.01`；
  - 包含三个二级标题：`## Changes`、`## Known issues`、`## Upgrade notes`（大小写不敏感；也容忍中文别名 `## 变更`、`## 已知问题`、`## 升级注意`）；
  - `## Approval`、`## Verification` 等额外章节可选，原样保留。
- **校验时机**：`plan` 在非 DT 阶段缺少该文件、缺少一级标题或缺少任一必需二级标题时直接失败（退出码 1），错误信息会指出 `docs/releases/<产品版本>.md` 或缺少的章节，不会进入打包/发布。启用 `workflow_dispatch` 的人工发布在 `plan` 阶段就会拦住。
- **DT 行为**：没有说明文件时继续自动生成；有文件时按同一规则校验并使用。
- plan 的 JSON / `GITHUB_OUTPUT` 增加 `notes_source`：人工阶段是 `docs/releases/<产品版本>.md`，自动生成时是 `generated`。
- `plan --root <仓库根>` 指定读取 `docs/releases/` 的仓库根（默认脚本上级两级）。`--notes-file <路径>` 把最终正文写到该文件（工作流写到 `dist/notes.md`，再作为 Release body 上传）。
- 样例与夹具：[`fixtures/at-d-manual.json`](fixtures/at-d-manual.json) 与 [`fixtures/notes/docs/releases/26Q4.08.AT-D.01.md`](fixtures/notes/docs/releases/26Q4.08.AT-D.01.md)。

## 本地试算

```bash
python3 scripts/release/test_cocktail_release.py
python3 scripts/release/cocktail_release.py validate '26Q4.08.AT-D.01+B1842'
```

用夹具看会不会发版，不访问 GitHub：

```bash
python3 scripts/release/cocktail_release.py plan \
  --mode auto \
  --build-id 12 \
  --now 2026-10-04T00:00:00Z \
  --fixture path/to/prs.json
```

人工 AT-D 夹具（使用夹具目录里的说明源，不依赖真实 `docs/releases/`）：

```bash
python3 scripts/release/cocktail_release.py plan \
  --mode manual \
  --stage AT-D \
  --bump major \
  --minor 01 \
  --build-id 1842 \
  --now 2026-12-17T00:00:00Z \
  --fixture scripts/release/fixtures/at-d-manual.json \
  --root scripts/release/fixtures/notes \
  --notes-file /tmp/notes.md
```

期望输出包含：

```json
{
  "release": "true",
  "version": "26Q4.08.AT-D.01",
  "full": "26Q4.08.AT-D.01+B1842",
  "tag": "v26Q4.08.AT-D.01",
  "prerelease": "true",
  "title": "Cocktail Manager 26Q4.08.AT-D.01",
  "notes_source": "docs/releases/26Q4.08.AT-D.01.md"
}
```

对真实工作树校验说明文件（不写文件）：

```bash
python3 scripts/release/cocktail_release.py plan \
  --mode manual --stage AT-D --bump major --minor 01 \
  --build-id 1842 --now 2026-12-17T00:00:00Z \
  --fixture scripts/release/fixtures/at-d-manual.json
```

夹具格式：

```json
{
  "since": null,
  "tags": ["2026Q4"],
  "prs": [
    {
      "number": 1,
      "title": "fix control plane",
      "merged_at": "2026-10-04T01:00:00Z",
      "labels": [],
      "files": ["crates/cocktail-control/src/lib.rs"]
    }
  ]
}
```

## 回写版本号

`set-version` 把产品版本转成 semver，并同步写入所有版本源：

```bash
python3 scripts/release/cocktail_release.py set-version \
  --version 26Q4.08.AT-D.01 \
  --build 1842
```

- 输出 `set-version: 26.4.8-AT-D-01+B1842`。
- 写入 `Cargo.toml`（workspace version）、`Cargo.lock`（工作区成员）、`admin/package.json`、`admin/package-lock.json`（根与 `packages[""]`）；不传 `--build` 则写 `26.4.8-AT-D-01`。
- 只改版本字段，不改依赖；外部依赖在 `Cargo.lock` 中的版本保持不动。

## 制品

Linux 和 Windows 各使用两个原生架构运行器。Linux 生成 deb、rpm 与 tar.gz，Windows 生成 ZIP，x64 具备 WiX 时还可生成 MSI。`asset-name` 与 `rename-dist` 均支持 `--arch x86_64` 和 `--arch aarch64`。每组同时生成对应的签名安装器，在临时目录离线安装并复验四个程序。发布任务确认两个架构的必需文件齐全，再为安装器和应用包生成统一的 `SHA256SUMS`。以下是按新规则命名的示例。

```text
Cocktail.26Q4.08.AT-D.01+B1842.Linux.x86_64.deb
Cocktail.26Q4.08.AT-D.01+B1842.Linux.x86_64.rpm
Cocktail.26Q4.08.AT-D.01+B1842.Linux.x86_64.tar.gz
Cocktail.26Q4.08.AT-D.01+B1842.Windows.x86_64.zip
Cocktail.26Q4.08.AT-D.01+B1842.Linux.aarch64.deb
Cocktail.26Q4.08.AT-D.01+B1842.Linux.aarch64.rpm
Cocktail.26Q4.08.AT-D.01+B1842.Linux.aarch64.tar.gz
Cocktail.26Q4.08.AT-D.01+B1842.Windows.aarch64.zip
```

正式仓库发布时，`download_links.py` 在发布说明末尾生成 Gitee、GH-Proxy 和 GitHub 直连下载表，`SHA256SUMS` 指向 GitHub。可在仓库根目录使用 `python3 scripts/release/download_links.py <tag>` 预览。

## Gitee 同步

[GitHub](https://github.com/CocktailMC/Cocktail) 为源仓库，[Gitee](https://gitee.com/cocktailmc/cocktail-panel) 为国内镜像。同步工具从公开 GitHub 仓库重新抓取 `main`、`codex/strict-component-signing` 和 `v` 开头的版本标签，按原名普通推送。不会推送本地工作树、备份分支、草稿或未公开提交，不强推，也不自动删除 Gitee 的引用。远端发生分叉时先比较历史再处理。

### 启用云端同步

1. 在 [Actions Secrets](https://github.com/CocktailMC/Cocktail/settings/secrets/actions) 添加 `GITEE_TOKEN`，使用具备目标仓库推送和发行版写入权限的专用账号。若 HTTPS 登录需要指定账号，在 Actions Variables 配置 `GITEE_USERNAME`。无需把本机 SSH 私钥交给工作流。
2. 重新运行开发分支的 [同步工作流](../../.github/workflows/sync-gitee.yml)。该分支的推送会补齐 Linux 引导脚本使用的 BT-D.02 和 ARM64 预发布附件。缺少令牌时只运行测试并在摘要中标记未写入。检查日志中的 `Checked … public refs` 和 `Verify Gitee`，再从 Gitee 对照文件摘要。
3. 工作流随相应分支生效。合入默认分支后，主分支推送、公开 Release 发布和手动运行都可触发。DT 流水线在发布成功后显式调用同步，避免依赖自动生成的发布事件。手动运行时可填写单个已发布的标签补传附件。

上传前，脚本核对 GitHub API 的文件大小和 SHA-256，上传后从 Gitee 回读校验。重跑时不覆盖同名附件。摘要冲突时任务失败，请人工核对两端来源。Git 标签和发行附件是两套独立数据，仅同步 Git 不会产生下载附件。

### 本地按需同步

在仓库根目录使用 Python 3.11 或更高版本。脚本仅为当前 Git 子进程使用[经官方指纹核对的主机公钥](https://help.gitee.com/account/gitees-ssh-key-fingerprints/)，不改变默认推送目标。

```sh
python3 scripts/release/sync_gitee.py --ssh --dry-run
python3 scripts/release/sync_gitee.py --ssh
# 下面的附件操作还需要环境变量 GITEE_TOKEN
python3 scripts/release/sync_gitee.py --ssh --bootstrap
python3 scripts/release/sync_gitee.py --ssh --release v26Q4.10.DT.01-arm64
```

包内的 deb/rpm 版本不带构建号。MSI 不是门禁：运行器上没有 WiX 时只发布 zip。**本文档不授权发布**；tag / GitHub Release 仍由维护者在 Actions 里手动执行并确认。
