import { Component, StrictMode } from 'react'
import type { ErrorInfo, ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import './index.css'
import App from './App.tsx'

function registerServiceWorker() {
  if (!import.meta.env.PROD) return
  if (!('serviceWorker' in navigator)) return
  if (!window.isSecureContext) return
  window.addEventListener('load', () => {
    navigator.serviceWorker.register('/sw.js').catch(() => undefined)
  })
}

registerServiceWorker()

type ErrorBoundaryProps = { children: ReactNode }
type ErrorBoundaryState = { error: Error | null }

/**
 * 兜底错误边界：任一页面渲染抛错时展示可恢复界面，而不是整页白屏。
 */
class ErrorBoundary extends Component<ErrorBoundaryProps, ErrorBoundaryState> {
  state: ErrorBoundaryState = { error: null }

  static getDerivedStateFromError(error: Error): ErrorBoundaryState {
    return { error }
  }

  componentDidCatch(error: Error, info: ErrorInfo) {
    console.error('管理端渲染异常', error, info.componentStack)
  }

  render() {
    const { error } = this.state
    if (error) {
      return (
        <div className="auth-gate">
          <main className="auth-gate-main">
            <div className="auth-card" role="alert">
              <p className="page-eyebrow">控制面异常</p>
              <h2>页面渲染失败</h2>
              <p className="meta">
                管理端遇到了未预期的错误，界面已停止更新。可以先重新加载；若反复出现，
                请保存下面的错误信息并反馈。
              </p>
              <pre
                className="console"
                style={{ whiteSpace: 'pre-wrap', maxHeight: 220 }}
              >
                {error.message || String(error)}
              </pre>
              <div className="wizard-actions">
                <span className="spacer" />
                <button
                  type="button"
                  className="btn btn-primary"
                  onClick={() => window.location.reload()}
                >
                  重新加载
                </button>
              </div>
            </div>
          </main>
        </div>
      )
    }
    return this.props.children
  }
}

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <ErrorBoundary>
      <App />
    </ErrorBoundary>
  </StrictMode>,
)
