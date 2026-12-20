import type { Instance } from './api'

/** Space-separated argv with double quotes. Backslashes in Windows paths stay literal. */
export function parseArgs(text: string): string[] {
  const args: string[] = []
  let token = ''
  let quoted = false
  let started = false
  for (let i = 0; i < text.length; i++) {
    const c = text[i]
    if (c === '"') {
      quoted = !quoted
    } else if (quoted && c === '\\' && (text[i + 1] === '"' || text[i + 1] === '\\')) {
      token += text[++i]
    } else if (!quoted && /\s/.test(c)) {
      if (started) args.push(token)
      token = ''
      started = false
      continue
    } else {
      token += c
    }
    started = true
  }
  if (quoted) throw new Error('启动参数的双引号未闭合')
  if (started) args.push(token)
  return args
}

export function formatArgs(args: string[]): string {
  return args.map(arg => !arg || /[\s"]/.test(arg)
    ? '"' + arg.replace(/["\\]/g, '\\$&') + '"'
    : arg).join(' ')
}

export function startupCommand({ spec }: Instance) {
  if (spec.core === 'demo') return '内置 Demo'
  if (!spec.command) return '尚未配置'
  return [spec.command, formatArgs(spec.args ?? [])].join(' ').trim()
}
