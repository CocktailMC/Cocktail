import { useState } from 'react'
import type { FormEvent } from 'react'
import { api, setSession, type AuthSession, type DatabaseConfig, type DatabaseKind } from './api'
import Wordmark from './Wordmark'

type Props = {
  busy: boolean
  configuredKind?: DatabaseKind
  onBusy: (v: boolean, label?: string) => void
  onDone: (session: AuthSession) => Promise<void>
}

const STEPS = ['欢迎', '数据库', '面板名称', '最高管理员'] as const
const DATABASE_NAMES: Record<DatabaseKind, string> = { postgresql: 'PostgreSQL', sqlite: 'SQLite', mysql: 'MySQL' }

export default function SetupPage({ busy, configuredKind, onBusy, onDone }: Props) {
  const [step, setStep] = useState(0)
  const [panelName, setPanelName] = useState('Cocktail Manager')
  const [username, setUsername] = useState('admin')
  const [password, setPassword] = useState('')
  const [confirm, setConfirm] = useState('')
  const [error, setError] = useState<string | null>(null)
  const [databaseKind, setDatabaseKind] = useState<DatabaseKind>(configuredKind ?? 'postgresql')
  const [primaryUrl, setPrimaryUrl] = useState('')
  const [standbyUrl, setStandbyUrl] = useState('')
  const [showUrls, setShowUrls] = useState(false)

  const database: DatabaseConfig = databaseKind === 'sqlite'
    ? { kind: 'sqlite' }
    : { kind: databaseKind, primary_url: primaryUrl.trim(), standby_url: standbyUrl.trim() }
  const sampleUrl = databaseKind === 'mysql'
    ? 'mysql://user:password@db.example:3306/cocktail'
    : 'postgresql://user:password@db.example:5432/cocktail'

  const canNext = () => {
    if (step === 0) return true
    if (step === 1) return Boolean(configuredKind) || databaseKind === 'sqlite' || primaryUrl.trim().length > 0
    if (step === 2) return panelName.trim().length > 0
    if (username.trim().length < 3) return false
    if (password.length < 8) return false
    if (password !== confirm) return false
    return true
  }

  const submit = async (e: FormEvent) => {
    e.preventDefault()
    if (busy || !canNext()) return
    setError(null)
    if (step < STEPS.length - 1) {
      if (step === 1 && !configuredKind) {
        onBusy(true, '正在检测数据库连接…')
        try {
          await api.testDatabase(database)
        } catch (err) {
          setError(err instanceof Error ? err.message : String(err))
          return
        } finally {
          onBusy(false)
        }
      }
      setStep((s) => s + 1)
      return
    }
    onBusy(true, '正在初始化数据库并创建最高管理员…')
    try {
      const session = await api.setup({
        username: username.trim(),
        password,
        panel_name: panelName.trim(),
        database: configuredKind ? undefined : database,
      })
      setSession(session)
      setPrimaryUrl('')
      setStandbyUrl('')
      await onDone(session)
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
    } finally {
      onBusy(false)
    }
  }

  return (
    <div className="auth-gate">
      <header className="topbar">
        <div className="topbar-brand">
          <Wordmark />
        </div>
      </header>
      <main className="auth-gate-main">
        <form className="auth-card" onSubmit={submit}>
          <p className="page-eyebrow">第一次打开控制面</p>
          <h2>初始化 Cocktail Manager</h2>
          <p className="meta">
            选择数据库、设置面板名称并创建最高管理员。完成后每次进入都需要登录。
          </p>

          <ol className="wizard-steps">
            {STEPS.map((label, i) => (
              <li
                key={label}
                className={
                  i === step ? 'active' : i < step ? 'done' : undefined
                }
              >
                <span className="step-num">{i + 1}</span>
                {label}
              </li>
            ))}
          </ol>

          {step === 0 && (
            <div className="setup-intro">
              <p>
                Cocktail Manager 会在这台机器上管理 Minecraft 实例。在创建服务器之前，请先指定最高管理员账号。
              </p>
              <ul className="home-help">
                <li>最高管理员可改面板名称、Webhook、以及所有实例。</li>
                <li>管理员密码使用 Argon2id 哈希后存储。</li>
                <li>可选环境变量 <code>COCKTAIL_API_TOKEN</code> 仍可用于脚本访问。</li>
              </ul>
            </div>
          )}

          {step === 1 && (
            <div className="settings">
              {configuredKind ? (
                <p>已配置 {DATABASE_NAMES[configuredKind]}，继续完成管理员初始化。</p>
              ) : (
                <>
                  <label>
                    数据库类型
                    <select value={databaseKind} onChange={(e) => {
                      setDatabaseKind(e.target.value as DatabaseKind)
                      setPrimaryUrl('')
                      setStandbyUrl('')
                    }}>
                      <option value="postgresql">PostgreSQL（推荐）</option>
                      <option value="sqlite">SQLite（本机文件）</option>
                      <option value="mysql">MySQL</option>
                    </select>
                  </label>
                  {databaseKind === 'sqlite' ? (
                    <p className="meta">自动创建本地数据文件 <code>data/cocktail.db</code>，适合单机部署。</p>
                  ) : (
                    <>
                      <label>
                        主数据库连接地址
                        <input type={showUrls ? 'text' : 'password'} value={primaryUrl} onChange={(e) => setPrimaryUrl(e.target.value)} placeholder={sampleUrl} autoComplete="off" spellCheck={false} />
                      </label>
                      <label>
                        备数据库连接地址（可选）
                        <input type={showUrls ? 'text' : 'password'} value={standbyUrl} onChange={(e) => setStandbyUrl(e.target.value)} placeholder={sampleUrl.replace('db.example', 'standby.example')} autoComplete="off" spellCheck={false} />
                      </label>
                      <button type="button" className="btn btn-ghost" onClick={() => setShowUrls((value) => !value)}>{showUrls ? '隐藏连接信息' : '显示连接信息'}</button>
                      <p className="meta">连接现有的数据库，继续时自动检测连接。备库应与主库保持复制，并由数据库高可用服务在故障时完成晋升。</p>
                    </>
                  )}
                </>
              )}
            </div>
          )}

          {step === 2 && (
            <div className="settings">
              <label>
                控制面显示名称
                <input
                  value={panelName}
                  onChange={(e) => setPanelName(e.target.value)}
                  autoFocus
                />
              </label>
            </div>
          )}

          {step === 3 && (
            <div className="settings">
              <label>
                用户名
                <input
                  value={username}
                  onChange={(e) => setUsername(e.target.value)}
                  autoComplete="username"
                  autoFocus
                />
              </label>
              <label>
                密码（至少 8 位）
                <input
                  type="password"
                  value={password}
                  onChange={(e) => setPassword(e.target.value)}
                  autoComplete="new-password"
                />
              </label>
              <label>
                确认密码
                <input
                  type="password"
                  value={confirm}
                  onChange={(e) => setConfirm(e.target.value)}
                  autoComplete="new-password"
                />
              </label>
              {password && confirm && password !== confirm && (
                <p className="field-warn">两次密码不一致</p>
              )}
            </div>
          )}

          {error && (
            <div className="error-banner" role="alert">
              <span>
                <i className="fa fa-exclamation-circle" /> {error}
              </span>
            </div>
          )}

          <div className="wizard-actions">
            {step > 0 ? (
              <button
                type="button"
                className="btn btn-ghost"
                onClick={() => setStep((s) => s - 1)}
              >
                上一步
              </button>
            ) : (
              <span />
            )}
            <span className="spacer" />
            <button
              type="submit"
              className="btn btn-primary"
              disabled={busy || !canNext()}
            >
              {step === 1 && !configuredKind ? '检测并继续' : step < STEPS.length - 1 ? '继续' : '安装并进入'}
            </button>
          </div>
        </form>
      </main>
    </div>
  )
}
