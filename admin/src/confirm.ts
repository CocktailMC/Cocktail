/**
 * 危险操作统一二次确认。
 *
 * - 默认用 `window.confirm` 弹一个带不可恢复提示的确认框；
 * - 传了 `requireText` 时改用 `window.prompt`，要求用户大小写敏感地输入
 *   指定文本（通常是实例名 / 世界名），输错或取消都视为放弃。
 */

export type ConfirmDangerOptions = {
  /** 一句话说明要做什么，例如「删除实例 coffee」。 */
  title: string
  /** 补充影响范围，例如「将一并删除工作目录与全部备份」。 */
  detail?: string
  /** 要求用户原样输入的文本；传入后使用 window.prompt。 */
  requireText?: string
}

const IRREVERSIBLE = '此操作不可恢复，请确认。'

export function confirmDanger(opts: ConfirmDangerOptions): boolean {
  const lines: string[] = [opts.title]
  if (opts.detail) lines.push('', opts.detail)

  if (opts.requireText != null) {
    const answer = window.prompt(
      `${lines.join('\n')}\n\n${IRREVERSIBLE}\n请输入「${opts.requireText}」以确认：`,
      '',
    )
    if (answer === null) return false
    if (answer !== opts.requireText) {
      window.alert('输入不匹配，已取消操作。')
      return false
    }
    return true
  }

  lines.push('', IRREVERSIBLE)
  return window.confirm(lines.join('\n'))
}
