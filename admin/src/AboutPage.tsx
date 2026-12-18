import { BrandImg } from './BrandImg'
import { useEffect, useState } from 'react'
import { api, type HealthInfo, type PanelSettings } from './api'
import { BRAND, distroLabel } from './brandIcons'
import Wordmark from './Wordmark'
import VersionBadge from './VersionBadge'
import './about.css'

declare const __APP_VERSION__: string
declare const __BUILD_TAG__: string

/** Cargo/npm semver（如 26.4.8-AT-D-01）→ 产品版本 26Q4.08.AT-D.01；无法识别时原样展示。 */
function productVersion(raw: string): string {
  const base = raw.split('+')[0]
  const match = /^(\d{2})\.(\d+)\.(\d+)-(.+)$/.exec(base)
  if (!match) return raw
  const [, year, quarter, major, pre] = match
  const stage = /^(AT-D|BT-D|RC-D|LTS|DT|DP|AT|BT|RC|GA|HF)(?:-(\d+))?$/.exec(pre)
  if (!stage) return raw
  const minor = stage[2] ? `.${stage[2].padStart(2, '0')}` : ''
  return `${year}Q${quarter}.${major.padStart(2, '0')}.${stage[1]}${minor}`
}

const ADMIN_VERSION_RAW =
  typeof __APP_VERSION__ === 'string' ? __APP_VERSION__ : 'dev'
const ADMIN_VERSION = productVersion(ADMIN_VERSION_RAW)
const BUILD_TAG = typeof __BUILD_TAG__ === 'string' ? __BUILD_TAG__ : ''

const REPO = 'https://github.com/CocktailMC/Cocktail'

const DATA_TREE = `data/
  cocktail.db        # SQLite 数据库
  state.json         # SQLite 兼容快照
  database.json      # 外部数据库加密连接配置
  .database.key      # 外部数据库配置密钥
  master.key         # 加密主密钥（首次启动随机生成）
  master.salt        # passphrase 模式下的随机盐
  audit.jsonl        # 审计日志（按操作追加）
  instances/<id>/    # 各服工作目录
  logs/              # 控制台与审计
  backups/           # 备份归档`

type DockerInfo = { available: boolean; version?: string; message: string }

type Fleet = {
  total: number
  running: number
  stopped: number
  starting: number
  crashed: number
  docker: DockerInfo
}

type DocText = { license: string; notice: string }

/** SPA 回退会把缺失的静态文件换成 index.html，这里拒收 HTML。 */
function plainText(raw: string): string {
  const head = raw.slice(0, 200).toLowerCase()
  if (head.includes('<!doctype html') || head.includes('<html')) return ''
  return raw
}

function isoDay(iso?: string | null): string {
  if (!iso) return '—'
  return iso.slice(0, 10)
}

export default function AboutPage() {
  const [env, setEnv] = useState<HealthInfo | null>(null)
  const [settings, setSettings] = useState<PanelSettings | null>(null)
  const [fleet, setFleet] = useState<Fleet | null>(null)
  const [docs, setDocs] = useState<DocText | null>(null)

  useEffect(() => {
    let alive = true
    api
      .health()
      .then((h) => {
        if (alive) setEnv(h)
      })
      .catch(() => undefined)
    api
      .getSettings()
      .then((s) => {
        if (alive) setSettings(s)
      })
      .catch(() => undefined)
    api
      .fleetSummary()
      .then((f) => {
        if (alive) setFleet(f)
      })
      .catch(() => undefined)
    return () => {
      alive = false
    }
  }, [])

  useEffect(() => {
    let alive = true
    Promise.all([
      fetch('/licenses/LICENSE.txt')
        .then((r) => (r.ok ? r.text() : ''))
        .catch(() => ''),
      fetch('/licenses/NOTICE.txt')
        .then((r) => (r.ok ? r.text() : ''))
        .catch(() => ''),
    ]).then(([license, notice]) => {
      if (!alive) return
      setDocs({
        license: plainText(license).trim(),
        notice: plainText(notice).trim(),
      })
    })
    return () => {
      alive = false
    }
  }, [])

  const docker = fleet?.docker
  const distro = distroLabel(env?.distro_name, env?.distro_id, env?.os)
  const bind = settings?.bind || '0.0.0.0:11011'
  const dbPath = settings?.db_path || 'data/cocktail.db'

  return (
    <div className="about-page">
      <figure className="about-hero-art">
        <div className="about-panes" aria-hidden>
          <span className="about-pane" />
          <span className="about-pane" />
          <span className="about-pane" />
          <span className="about-pane" />
          <span className="about-pane" />
          <span className="about-pane" />
          <span className="about-pane" />
        </div>
        <div className="about-hero-lockup">
          <Wordmark className="about-hero-wordmark" />
          <VersionBadge />
        </div>
        <figcaption>Build Everything</figcaption>
      </figure>

      <div className="about-grid">
        <section className="card-panel about-card">
          <h3 className="card-title">Cocktail 版本</h3>
          <table className="info-table">
            <tbody>
              <tr>
                <td>控制面</td>
                <td>
                  <code>cocktail-control</code> · {env?.version ?? '—'}
                </td>
              </tr>
              <tr>
                <td>发布通道</td>
                <td>{env?.release ?? '—'}</td>
              </tr>
              <tr>
                <td>源码标记</td>
                <td>
                  <code>{BUILD_TAG || '源码构建'}</code>
                </td>
              </tr>
              <tr>
                <td>管理端</td>
                <td>
                  <code>cocktail-admin</code> · {ADMIN_VERSION}
                </td>
              </tr>
              <tr>
                <td>插件宿主</td>
                <td>
                  {env?.plugin_host ?? '未配置'}
                  {env?.plugin_host_ok ? ' · 就绪' : ' · 未连接'}
                  {typeof env?.plugins === 'number'
                    ? ` · ${env.plugins} 个插件`
                    : ''}
                </td>
              </tr>
              <tr>
                <td>Docker</td>
                <td>
                  {docker?.available ? '就绪' : '不可用'}
                  {docker?.version ? ` · ${docker.version}` : ''}
                </td>
              </tr>
              <tr>
                <td>数据表</td>
                <td>
                  <code>{dbPath}</code>
                </td>
              </tr>
            </tbody>
          </table>
        </section>

        <section className="card-panel about-card">
          <h3 className="card-title">系统环境</h3>
          <table className="info-table">
            <tbody>
              <tr>
                <td>操作系统</td>
                <td>{distro}</td>
              </tr>
              <tr>
                <td>发行版</td>
                <td>
                  {[env?.distro_id, env?.distro_version]
                    .filter(Boolean)
                    .join(' ') || '—'}
                  {env?.wsl ? ' · WSL' : ''}
                </td>
              </tr>
              <tr>
                <td>架构</td>
                <td>
                  {env?.arch ?? '—'}
                  {env?.family ? ` · ${env.family}` : ''}
                </td>
              </tr>
              <tr>
                <td>内核</td>
                <td className="about-mono">{env?.kernel ?? '—'}</td>
              </tr>
              <tr>
                <td>主机名</td>
                <td className="about-mono">{env?.hostname ?? '—'}</td>
              </tr>
              <tr>
                <td>监听地址</td>
                <td className="about-mono">{bind}</td>
              </tr>
              <tr>
                <td>实例</td>
                <td>
                  {fleet
                    ? `${fleet.total} 个 · 运行 ${fleet.running} · 已停止 ${fleet.stopped} · 异常 ${fleet.crashed}`
                    : '—'}
                </td>
              </tr>
              <tr>
                <td>鉴权</td>
                <td>
                  {env?.auth_required ? '已启用' : '未启用'}
                  {settings?.env_api_token_set ? ' · COCKTAIL_API_TOKEN 已配置' : ''}
                </td>
              </tr>
            </tbody>
          </table>
        </section>

        <section className="card-panel about-card">
          <h3 className="card-title">协议与合规</h3>
          <table className="info-table">
            <tbody>
              <tr>
                <td>LICENSE</td>
                <td>Apache License 2.0 · 允许商用、修改、分发，需保留版权与声明，不提供担保</td>
              </tr>
              <tr>
                <td>NOTICE</td>
                <td>Cocktail Manager · Copyright 2026 CocktailMC</td>
              </tr>
              <tr>
                <td>第三方组件</td>
                <td>
                  Rust crates、React、Vite、SQLite、Docker 等，遵循各自许可证
                </td>
              </tr>
              <tr>
                <td>商标</td>
                <td>
                  Minecraft 是 Mojang Studios / Microsoft 的商标；本项目与官方无关
                </td>
              </tr>
            </tbody>
          </table>

          <div className="about-docs">
            <details className="about-doc">
              <summary>
                <span>LICENSE.txt · Apache-2.0</span>
                <span className="about-doc-hint">展开全文</span>
              </summary>
              <pre>
                {docs?.license ||
                  '未找到 /licenses/LICENSE.txt（生产环境随 dist 一起部署后可见）。'}
              </pre>
            </details>
            <details className="about-doc">
              <summary>
                <span>NOTICE.txt · 归属声明</span>
                <span className="about-doc-hint">展开全文</span>
              </summary>
              <pre>
                {docs?.notice ||
                  '未找到 /licenses/NOTICE.txt（生产环境随 dist 一起部署后可见）。'}
              </pre>
            </details>
          </div>
          <p className="about-links">
            <a
              href={`${REPO}/blob/main/LICENSE`}
              target="_blank"
              rel="noreferrer"
            >
              仓库内 LICENSE
            </a>
            <a
              href="https://www.apache.org/licenses/LICENSE-2.0"
              target="_blank"
              rel="noreferrer"
            >
              apache.org/licenses
            </a>
          </p>
        </section>

        <section className="card-panel about-card">
          <h3 className="card-title">技术栈</h3>
          <div className="about-stack">
            <span>
              <BrandImg src={BRAND.rust} alt="" height={14} /> Rust · Axum
            </span>
            <span>
              <BrandImg src={BRAND.react} alt="" height={14} /> React 19
            </span>
            <span>
              <BrandImg src={BRAND.typescript} alt="" height={14} /> TypeScript
            </span>
            <span>
              <BrandImg src={BRAND.docker} alt="" height={14} /> Docker / Podman
            </span>
            <span>
              <BrandImg src={BRAND.openjdk} alt="" height={14} /> Java · Temurin
            </span>
            <span>
              <BrandImg src={BRAND.github} alt="" height={14} /> CocktailMC
            </span>
          </div>
          <ul className="about-facts">
            <li>
              控制面用 Rust 管进程与 Docker，实例状态落在{' '}
              所选数据库，SQLite 模式额外保留 <code>data/state.json</code> 兼容快照。
            </li>
            <li>
              Windows 网络防护：防火墙分组 <code>Cocktail</code>，踢连接走 IP Helper
              （<code>SetTcpEntry</code>）。
            </li>
            <li>
              HTTP(S) 代理适配中文环境：Modrinth / Hangar / Spiget
              装核装插件走系统代理或 <code>COCKTAIL_PROXY</code>。
            </li>
            <li>
              热接管：控制面重启后认回仍在跑的 Java 进程，并通过命名管道继续写控制台。
            </li>
          </ul>
        </section>

        <section className="card-panel about-card about-full">
          <h3 className="card-title">数据目录</h3>
          <pre className="about-tree">{DATA_TREE}</pre>
          <p className="about-meta">
            路径相对控制面工作目录；Linux 包数据在 <code>/var/lib/cocktail</code>，
            MSI 安装在 <code>%ProgramData%\Cocktail</code>。
          </p>
        </section>

        <section className="card-panel about-card about-full">
          <h3 className="card-title">账号与运行参数</h3>
          <div className="about-grid-inner">
            <table className="info-table">
              <tbody>
                <tr>
                  <td>最高管理员</td>
                  <td>{settings?.admin_username ?? env?.admin_username ?? '—'}</td>
                </tr>
                <tr>
                  <td>账号创建</td>
                  <td>{isoDay(settings?.admin_created_at)}</td>
                </tr>
                <tr>
                  <td>面板名称</td>
                  <td>{settings?.panel_name ?? env?.panel_name ?? 'Cocktail Manager'}</td>
                </tr>
              </tbody>
            </table>
            <table className="info-table">
              <tbody>
                <tr>
                  <td>崩溃 Webhook</td>
                  <td>
                    {settings?.webhook_url
                      ? '面板内已配置'
                      : settings?.env_webhook_set
                        ? '环境变量已配置'
                        : '未配置'}
                  </td>
                </tr>
                <tr>
                  <td>QQ 机器人</td>
                  <td>{settings?.qq_ready ? '配置齐全' : '未启用'}</td>
                </tr>
                <tr>
                  <td>默认本地地址</td>
                  <td>
                    <code>http://127.0.0.1:11011</code>
                  </td>
                </tr>
              </tbody>
            </table>
          </div>
        </section>
      </div>

      <footer className="about-foot">
        <span>Cocktail Manager {env?.release ?? ''}</span>
        <span>Apache-2.0 · Copyright 2026 CocktailMC</span>
        <span>本机 {bind}</span>
        <span>非 Mojang Studios / Microsoft 官方产品</span>
      </footer>
    </div>
  )
}

