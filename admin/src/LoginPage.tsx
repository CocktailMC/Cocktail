import { useState } from 'react'
import type { FormEvent } from 'react'
import { api, setSession, type AuthSession } from './api'
import Wordmark from './Wordmark'

type Props = {
  hintUsername?: string | null
  panelName?: string
  busy: boolean
  offline?: boolean
  onBusy: (v: boolean, label?: string) => void
  onDone: (session: AuthSession) => Promise<void>
  onRetryHealth?: () => void
}

export default function LoginPage({
  hintUsername,
  panelName,
  busy,
  offline,
  onBusy,
  onDone,
  onRetryHealth,
}: Props) {
  const [username, setUsername] = useState(hintUsername ?? '')
  const [password, setPassword] = useState('')
  const [totp, setTotp] = useState('')
  const [needTotp, setNeedTotp] = useState(false)
  const [error, setError] = useState<string | null>(null)

  const submit = async (e: FormEvent) => {
    e.preventDefault()
    if (busy || offline) return
    if (totp.trim() && !/^\d{6}$/.test(totp.trim())) {
      setError('动态码应为 6 位数字')
      return
    }
    onBusy(true, '正在登录…')
    setError(null)
    try {
      const code = totp.trim() ? Number(totp.trim()) : undefined
      const session = await api.login({
        username: username.trim(),
        password,
        totp_code: code,
      })
      setSession(session)
      await onDone(session)
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err)
      if (msg.includes('2FA')) {
        setNeedTotp(true)
      }
      setError(msg)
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
          <p className="page-eyebrow">控制面登录</p>
          <h2>登录管理面板</h2>
          <p className="meta">
            {panelName ? `${panelName} · ` : ''}使用分配给你的账号登录。
          </p>

          {offline && (
            <div className="error-banner" role="alert">
              <span>暂时无法加载控制面数据，请检查服务和网络连接。</span>
              {onRetryHealth && (
                <button type="button" className="link-btn" onClick={onRetryHealth}>
                  重试
                </button>
              )}
            </div>
          )}

          <div className="settings">
            <label>
              用户名
              <input
                value={username}
                onChange={(e) => setUsername(e.target.value)}
                autoComplete="username"
                autoFocus
                disabled={offline}
              />
            </label>
            <label>
              密码
              <input
                type="password"
                value={password}
                onChange={(e) => setPassword(e.target.value)}
                autoComplete="current-password"
                disabled={offline}
              />
            </label>
            <label>
              动态码 (2FA)
              <input
                value={totp}
                onChange={(e) => setTotp(e.target.value)}
                placeholder={needTotp ? '请输入 6 位验证码' : '未开启 2FA 可留空'}
                inputMode="numeric"
                autoComplete="one-time-code"
                disabled={offline}
              />
            </label>
          </div>

          {error && (
            <div className="error-banner" role="alert">
              <span>{error}</span>
            </div>
          )}

          <div className="wizard-actions">
            <span className="spacer" />
            <button
              type="submit"
              className="btn btn-primary"
              disabled={busy || offline || !username.trim() || !password}
            >
              登录
            </button>
          </div>
        </form>
      </main>
    </div>
  )
}
