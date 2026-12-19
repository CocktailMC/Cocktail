package main

import (
	"charm.land/bubbles/v2/textinput"
	tea "charm.land/bubbletea/v2"
	"charm.land/lipgloss/v2"
	"context"
	"errors"
	"fmt"
	"github.com/charmbracelet/x/ansi"
	"github.com/charmbracelet/x/term"
	"os"
	"path/filepath"
	"strings"
	"time"
)

type row struct{ key, title, detail string }
type screen struct {
	page string
	pos  int
}
type ui struct {
	screen
	trail           []screen
	opts            options
	rows            []row
	width, height   int
	prompt          textinput.Model
	note, installed string
	lines           []string
	versions        []release
	selected        source
	cancel          context.CancelFunc
	send            func(tea.Msg)
	frame, serial   int
	since           time.Time
	launch          bool
	retryDir        bool
}
type tick int
type output struct {
	id   int
	line string
}
type result struct {
	id       int
	task     string
	versions []release
	src      source
	err      error
}

func runUI(o options) error {
	if !term.IsTerminal(os.Stdin.Fd()) || !term.IsTerminal(os.Stdout.Fd()) {
		return errors.New(tr("TUI 需要交互式终端。脚本请使用 install --yes，或查看 --help"))
	}
	m := newUI(o)
	p := tea.NewProgram(m)
	m.send = p.Send
	if _, err := p.Run(); err != nil {
		return err
	}
	if m.launch {
		return startApp(m.opts)
	}
	return nil
}
func newUI(o options) *ui {
	m := &ui{opts: o, width: 80, height: 24}
	m.open("home")
	return m
}
func (m *ui) Init() tea.Cmd { return nil }
func (m *ui) home() tea.Cmd {
	m.trail = nil
	m.retryDir = false
	return m.open("home")
}
func (m *ui) push(page string) tea.Cmd {
	m.trail = append(m.trail, m.screen)
	return m.open(page)
}
func (m *ui) back() tea.Cmd {
	if len(m.trail) == 0 {
		return m.home()
	}
	prev := m.trail[len(m.trail)-1]
	m.trail = m.trail[:len(m.trail)-1]
	cmd := m.open(prev.page)
	m.pos = max(0, min(prev.pos, len(m.rows)-1))
	return cmd
}

func (m *ui) open(page string) tea.Cmd {
	m.screen = screen{page, 0}
	m.note = ""
	m.rows = nil
	o := &m.opts
	switch page {
	case "home":
		m.installed = tr("尚未安装")
		rec, err := metadata(filepath.Join(o.dir, "app"))
		if err == nil {
			m.installed = rec.label()
		} else if !os.IsNotExist(err) {
			m.installed = tr("目录受保护")
			m.note = err.Error()
		}
		m.rows = []row{
			{"install", tr("安装 Cocktail"), tr("选择发布包、源码或本地文件")},
			{"upgrade", tr("升级 / 重装"), tr("备份现有程序后替换")},
			{"start", tr("启动管理面板"), tr("在当前终端前台运行")},
			{"info", tr("查看安装详情"), tr("版本、来源和历史程序备份")},
			{"rollback", tr("回滚程序"), tr("选择旧版本，不回滚数据库")},
			{"uninstall", tr("卸载程序"), tr("保留数据和历史备份")},
			{"dir", tr("更改安装目录"), tr("切换要管理的安装位置")},
			{"doctor", tr("检查编译环境"), "Git / Rust / Node.js / npm"},
			{"language", languageLabel(), "L · " + names[language]},
			{"services", tr("网络与服务"), "S · " + serviceInfo(o.dir)},
			{"quit", tr("退出"), ""},
		}
		if err == nil {
			m.pos = 1
		}
	case "services":
		m.rows = []row{
			{"network", tr("监听地址"), "IP:PORT"},
			{"background", tr("后台启动"), serviceInfo(o.dir)},
			{"stop", tr("停止服务"), ""},
			{"restart", tr("重启服务"), ""},
			{"service-install", tr("注册自动服务"), serviceName(o.dir)},
			{"service-remove", tr("移除系统服务"), ""},
			{"home", tr("返回主菜单"), ""},
		}
	case "language":
		for i, code := range codes {
			m.rows = append(m.rows, row{code, names[i], code})
		}
		m.pos = language
	case "method":
		m.rows = []row{
			{"download", tr("预编译安装"), tr("下载匹配系统和架构的官方发布包")},
			{"source", tr("从 GitHub 编译"), tr("选择发行标签或 main 分支")},
			{"local", tr("编译本地源码"), tr("使用现有 Cocktail 工作区")},
			{"archive", tr("本地离线安装"), "ZIP / tar.gz + SHA-256"},
		}
	case "channel":
		m.rows = []row{
			{"latest", tr("最新版本"), tr("包含 AT 等预发布版本")},
			{"versions", tr("选择发行版本"), tr("浏览版本列表、日期和可用包")},
			{"stable", tr("最新正式版"), tr("排除预发布版")},
			{"tag", tr("手动输入标签"), "v26Q4.08.AT.01"},
		}
		if o.mode == "source" {
			m.rows = append(m.rows, row{"main", tr("main 开发分支"), tr("构建最新开发代码")})
		}
	case "versions":
		for _, r := range m.versions {
			m.rows = append(m.rows, row{r.Tag, r.describe(), ""})
		}
	case "rollback":
		for _, name := range backups(o.dir) {
			if validBackup(o.dir, name) {
				r, _ := metadata(filepath.Join(o.dir, name))
				m.rows = append(m.rows, row{name, r.label(), name})
			}
		}
		if len(m.rows) == 0 {
			m.note = tr("没有可用的程序备份。按 Esc 返回。")
		}
	case "network", "dir", "tag", "local", "archive", "hash":
		m.prompt = textinput.New()
		m.prompt.Prompt = "› "
		m.prompt.CharLimit = 1024
		m.prompt.SetWidth(max(12, min(78, m.width-12)))
		m.prompt.Placeholder = map[string]string{"network": defaultBind, "dir": tr("请输入安装根目录"), "tag": "v26Q4.08.AT.01", "local": tr("包含 Cargo.toml 和 admin 的目录"), "archive": tr("安装包完整路径"), "hash": tr("64 位 SHA-256")}[page]
		m.prompt.SetValue(map[string]string{"network": o.bind, "dir": o.dir, "tag": o.version, "local": o.sourceDir, "archive": o.archive, "hash": o.hash}[page])
		m.prompt.CursorEnd()
		return m.prompt.Focus()
	case "confirm":
		m.rows = []row{{"execute", tr("确认 ·") + " " + actionName(o.action), tr("Enter 执行")}, {"back", tr("取消"), tr("返回上一步")}}
		if o.action == "install" || o.action == "upgrade" {
			m.rows = append(m.rows, row{"toggle", tr("完成后启动"), map[bool]string{true: tr("开启"), false: tr("关闭")}[o.start] + "  ·  " + tr("空格切换")})
		}
		if o.action == "uninstall" || o.action == "rollback" || o.action == "stop" || o.action == "service-install" || o.action == "service-remove" || o.action == "network" && external(o.bind) {
			m.pos = 1
		}
	case "info":
		m.lines = status(o.dir)
	case "doctor":
		m.lines = append(toolReport(), tr("建议 Rust 1.85+、Node.js 22.12+ 和本机 C/C++ 工具链。"), tr("预编译安装和本地包无需以上工具。"))
	case "done", "failure":
		m.rows = []row{{"home", tr("返回主菜单"), ""}, {"quit", tr("退出"), ""}}
		if page == "done" && o.action != "uninstall" && !isOperation(o.action) {
			m.rows = append([]row{{"start", tr("立即启动"), tr("前台运行")}}, m.rows...)
		}
	}
	return nil
}
func actionName(action string) string {
	return map[string]string{"network": tr("监听地址"), "background": tr("后台启动"), "stop": tr("停止服务"), "restart": tr("重启服务"), "service-install": tr("注册自动服务"), "service-remove": tr("移除系统服务"), "install": tr("安装"), "upgrade": tr("升级"), "uninstall": tr("卸载"), "rollback": tr("回滚")}[action]
}

func (m *ui) submit() tea.Cmd {
	v := strings.Trim(strings.TrimSpace(m.prompt.Value()), "\"")
	if v == "" {
		m.note = tr("内容不能为空")
		return nil
	}
	if m.page == "dir" || m.page == "local" || m.page == "archive" {
		if strings.HasPrefix(v, "~/") {
			if home, err := os.UserHomeDir(); err == nil {
				v = filepath.Join(home, v[2:])
			}
		}
		path, err := filepath.Abs(v)
		if err != nil {
			m.note = err.Error()
			return nil
		}
		v = path
	}
	switch m.page {
	case "network":
		addr, e := validBind(v)
		if e != nil {
			m.note = e.Error()
			return nil
		}
		m.opts.bind = addr
	case "dir":
		m.opts.dir = v
		if m.retryDir {
			return m.busy("plan")
		}
		return m.home()
	case "local":
		m.opts.sourceDir = v
	case "archive":
		m.opts.archive = v
		return m.push("hash")
	case "hash":
		if !validHash(v) {
			m.note = tr("校验值须为 64 位十六进制字符")
			return nil
		}
		m.opts.hash = v
	case "tag":
		if !strings.HasPrefix(v, "v") {
			v = "v" + v
		}
		m.opts.version = v
	}
	return m.busy("plan")
}

func pulse(id int) tea.Cmd {
	return tea.Tick(120*time.Millisecond, func(time.Time) tea.Msg { return tick(id) })
}
func (m *ui) busy(task string) tea.Cmd {
	ctx, cancel := context.WithCancel(context.Background())
	m.cancel = cancel
	m.serial++
	id, o, s, send := m.serial, m.opts, m.selected, m.send
	m.since = time.Now()
	m.lines = []string{map[string]string{"plan": tr("检查目录与安装来源…"), "list": tr("读取 GitHub 发行记录…"), "execute": actionName(o.action) + "…"}[task]}
	m.push("busy")
	return tea.Batch(pulse(id), func() tea.Msg {
		msg := result{id: id, task: task}
		o.notify = func(line string) {
			if send != nil {
				send(output{id, line})
			}
		}
		switch task {
		case "list":
			msg.versions, msg.err = catalog(ctx, false)
		case "plan":
			msg.src, msg.err = plan(ctx, o)
		case "execute":
			msg.err = execute(ctx, o, s)
		}
		return msg
	})
}

func (m *ui) finish(r result) tea.Cmd {
	if r.id != m.serial || m.page != "busy" {
		return nil
	}
	m.cancel()
	m.cancel = nil
	if r.err != nil {
		var denied *installPermissionError
		if m.opts.action == "install" && errors.As(r.err, &denied) {
			m.trail = nil
			m.retryDir = true
			cmd := m.open("dir")
			m.note = tr("无法写入此目录。请改为可写路径，按 Enter 重新确认安装，Esc 返回主菜单。")
			if exe, err := os.Executable(); err == nil && platform == "windows" && strings.EqualFold(m.opts.dir, defaultDir()) {
				portable := filepath.Join(filepath.Dir(exe), "Cocktail-portable")
				m.prompt.SetValue(portable)
				m.prompt.CursorEnd()
				m.note = tr("原目录不可写。已填入便携目录，可编辑。Enter 重新确认，Esc 取消。")
			}
			return cmd
		}
		if r.task != "execute" {
			cmd := m.back()
			m.note = r.err.Error()
			return cmd
		}
		cmd := m.open("failure")
		m.note = r.err.Error()
		return cmd
	}
	switch r.task {
	case "list":
		m.versions = r.versions
		return m.open("versions")
	case "plan":
		m.selected = r.src
		return m.open("confirm")
	}
	if isOperation(m.opts.action) {
		m.lines = []string{operationResult(m.opts)}
	}
	if m.opts.start && m.opts.action != "uninstall" {
		m.launch = true
		return tea.Quit
	}
	return m.open("done")
}

func (m *ui) choose() tea.Cmd {
	if len(m.rows) == 0 {
		return m.back()
	}
	k := m.rows[m.pos].key
	o := &m.opts
	switch m.page {
	case "home":
		switch k {
		case "install", "upgrade", "rollback", "uninstall":
			*o = options{dir: o.dir, action: k, mode: "download", upgrade: k != "install", start: o.start && k != "uninstall"}
			if k == "rollback" {
				return m.push("rollback")
			}
			if k == "uninstall" {
				return m.busy("plan")
			}
			if found, err := check(*o); err != nil {
				m.note = err.Error()
				return nil
			} else if k == "upgrade" && !found {
				m.note = tr("这里还没有程序，请选择安装或更改安装目录。")
				return nil
			}
			return m.push("method")
		case "info", "dir", "doctor", "language", "services":
			return m.push(k)
		}
	case "services":
		if k == "home" {
			return m.home()
		}
		*o = options{dir: o.dir, action: k, mode: "download"}
		if k == "network" {
			o.bind, _ = savedBind(o.dir)
			return m.push("network")
		}
		return m.busy("plan")
	case "language":
		language = m.pos
		return m.home()
	case "method":
		o.sourceDir = ""
		o.version = ""
		o.archive = ""
		o.hash = ""
		o.stable = false
		o.mode = k
		if k == "local" {
			o.mode = "source"
			return m.push(k)
		}
		if k == "archive" {
			return m.push(k)
		}
		return m.push("channel")
	case "channel":
		o.stable = k == "stable"
		o.version = ""
		if k == "versions" {
			return m.busy("list")
		}
		if k == "tag" {
			return m.push("tag")
		}
		if k == "main" {
			o.version = k
		}
		return m.busy("plan")
	case "versions":
		o.version = k
		o.stable = false
		return m.busy("plan")
	case "rollback":
		o.backup = k
		return m.busy("plan")
	case "confirm":
		if k == "back" {
			return m.back()
		}
		if k == "toggle" {
			return m.toggle()
		}
		return m.busy("execute")
	}
	switch k {
	case "quit":
		return tea.Quit
	case "home":
		return m.home()
	case "start":
		app := filepath.Join(o.dir, "app")
		if _, err := metadata(app); err != nil {
			m.note = tr("这里还没有程序，请选择安装或更改安装目录。")
			return nil
		}
		if err := validateApp(app); err != nil {
			m.note = err.Error()
			return nil
		}
		m.launch = true
		return tea.Quit
	}
	return nil
}
func (m *ui) toggle() tea.Cmd {
	if m.page == "confirm" && len(m.rows) == 3 {
		m.opts.start = !m.opts.start
		pos := m.pos
		m.open("confirm")
		m.pos = pos
	}
	return nil
}
func (m *ui) editing() bool {
	switch m.page {
	case "network", "dir", "tag", "archive", "hash", "local":
		return true
	}
	return false
}
func (m *ui) Update(msg tea.Msg) (tea.Model, tea.Cmd) {
	switch v := msg.(type) {
	case tea.WindowSizeMsg:
		m.width = v.Width
		m.height = v.Height
		m.prompt.SetWidth(max(12, min(78, m.width-12)))
	case result:
		return m, m.finish(v)
	case output:
		if m.page == "busy" && v.id == m.serial {
			m.lines = append(m.lines, v.line)
			if len(m.lines) > 10 {
				m.lines = m.lines[1:]
			}
		}
	case tick:
		if m.page == "busy" && int(v) == m.serial {
			m.frame++
			return m, pulse(m.serial)
		}
	case tea.KeyPressMsg:
		key := v.String()
		if m.page == "busy" {
			if key == "ctrl+c" || key == "esc" {
				m.cancel()
				m.note = tr("正在停止，请等待清理完成。")
			}
			return m, nil
		}
		if key == "ctrl+c" {
			return m, tea.Quit
		}
		if key == "esc" {
			if m.page == "home" {
				return m, tea.Quit
			}
			if m.page == "done" || m.page == "failure" {
				return m, m.home()
			}
			return m, m.back()
		}
		if m.editing() {
			if key == "enter" {
				return m, m.submit()
			}
			m.note = ""
			break
		}
		switch key {
		case "s", "S":
			if m.page == "home" {
				return m, m.push("services")
			}
		case "l", "L":
			if m.page == "home" {
				return m, m.push("language")
			}
		case "q":
			return m, tea.Quit
		case "up", "k", "shift+tab":
			m.pos = (m.pos + max(1, len(m.rows)) - 1) % max(1, len(m.rows))
		case "down", "j", "tab":
			m.pos = (m.pos + 1) % max(1, len(m.rows))
		case "home":
			m.pos = 0
		case "end":
			m.pos = max(0, len(m.rows)-1)
		case "pgdown":
			m.pos = min(max(0, len(m.rows)-1), m.pos+8)
		case "pgup":
			m.pos = max(0, m.pos-8)
		case "space", " ":
			return m, m.toggle()
		case "enter":
			return m, m.choose()
		default:
			if len(key) == 1 && key[0] >= '1' && key[0] <= '9' && int(key[0]-'1') < len(m.rows) {
				m.pos = int(key[0] - '1')
			}
		}
	}
	if m.editing() {
		var cmd tea.Cmd
		m.prompt, cmd = m.prompt.Update(msg)
		return m, cmd
	}
	return m, nil
}

var (
	mint  = lipgloss.NewStyle().Foreground(lipgloss.Color("#48D6B0")).Bold(true)
	muted = lipgloss.NewStyle().Foreground(lipgloss.Color("#8799AB"))
	warn  = lipgloss.NewStyle().Foreground(lipgloss.Color("#F5AB65"))
	focus = lipgloss.NewStyle().Background(lipgloss.Color("#164A45")).Foreground(lipgloss.Color("#EDFFF8")).Bold(true)
)

func clean(s string) string {
	return strings.Map(func(r rune) rune {
		if r < 32 || r >= 127 && r < 160 {
			return ' '
		}
		return r
	}, ansi.Strip(s))
}
func (m *ui) View() tea.View {
	w := max(20, min(86, m.width-4))
	crop := func(s string) string { return ansi.Truncate(clean(s), w, "…") }
	var lines []string
	line := func(s string) { lines = append(lines, s) }
	warning := func(text string) {
		for _, part := range strings.Split(ansi.Hardwrap(text, w, false), "\n") {
			line(warn.Render(part))
		}
	}
	title := map[string]string{"services": tr("网络与服务"), "network": tr("监听地址"),
		"language": languageLabel(),
		"home":     tr("安装与维护"),
		"method":   tr("选择安装方式"),
		"channel":  tr("选择版本来源"),
		"versions": tr("发行版本"),
		"dir":      tr("安装根目录"),
		"tag":      tr("版本标签"),
		"archive":  tr("本地安装包"),
		"hash":     tr("输入 SHA-256"),
		"local":    tr("本地源码目录"),
		"confirm":  tr("确认 ·") + " " + actionName(m.opts.action),
		"rollback": tr("选择程序备份"),
		"busy":     tr("正在处理"),
		"done":     tr("完成 ·") + " " + actionName(m.opts.action),
		"failure":  tr("操作未完成"),
		"info":     tr("安装详情"),
		"doctor":   tr("编译环境"),
	}[m.page]
	line(ansi.Truncate(mint.Render("COCKTAIL")+"  "+title+"   "+muted.Render(platform+" / "+arch), w, "…"))
	line(muted.Render(strings.Repeat("─", w)))
	line(crop(tr("位置") + "  " + m.opts.dir))
	if m.page == "home" {
		line(crop(tr("当前") + "  " + m.installed))
	}
	if m.page == "services" {
		line(crop(bindInfo(m.opts.dir)))
		warning(serviceHint())
	}
	if m.page == "network" {
		line(crop("127.0.0.1:11011  ·  0.0.0.0:11011  ·  [::1]:11011"))
	}
	if m.page == "confirm" {
		if m.opts.action == "service-install" {
			warning(serviceHint())
		}
		if m.opts.action == "network" {
			if external(m.opts.bind) {
				warning(tr("非本机监听，HTTP 未加密，请限制访问"))
			}
			if os.Getenv("COCKTAIL_BIND") != "" {
				warning("COCKTAIL_BIND=" + clean(os.Getenv("COCKTAIL_BIND")))
			}
		}
		line(crop(tr("操作") + "  " + displayOrigin(m.selected.name)))
		if m.opts.action == "uninstall" || m.opts.action == "upgrade" {
			line(crop(tr("当前") + "  " + m.installed))
		}
		if m.opts.action == "rollback" {
			line(crop(tr("目标") + "  " + m.selected.tag))
		}
		if m.selected.hash != "" {
			line(muted.Render(crop("SHA-256  " + m.selected.hash)))
		}
		if m.opts.upgrade {
			warning(tr("先停服并备份。保留 data 和数据库，不回滚业务数据。"))
		}
		if m.opts.mode == "source" {
			warning(tr("编译将运行源码中的构建脚本，请确认来源可信。"))
		}
	}
	if m.editing() {
		line("")
		line(m.prompt.View())
	}
	if m.page == "method" {
		line(muted.Render(crop(tr("源码编译需要 Rust、Node.js、npm 及系统编译工具。"))))
	}
	if m.page == "busy" {
		line(mint.Render(fmt.Sprintf("%s  %s", string([]rune("⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏")[m.frame%10]), time.Since(m.since).Round(time.Second))))
	}
	switch m.page {
	case "busy", "info", "doctor", "failure", "done":
		limit := max(1, m.height-10-len(m.rows))
		if m.page == "done" {
			limit = min(limit, 3)
		}
		for _, s := range m.lines[max(0, len(m.lines)-limit):] {
			line(crop(s))
		}
	}
	if m.page == "done" && m.opts.action != "uninstall" && !isOperation(m.opts.action) {
		name, _ := launcher()
		line(crop(tr("启动") + "  " + filepath.Join(m.opts.dir, "app", name)))
	}
	line("")
	available := max(1, m.height-len(lines)-5)
	start := max(0, m.pos-available+1)
	for i := start; i < min(len(m.rows), start+available); i++ {
		r := m.rows[i]
		prefix := fmt.Sprintf("  %2d  ", i+1)
		if i == m.pos {
			prefix = fmt.Sprintf("› %2d  ", i+1)
		}
		label := clean(r.title)
		if r.detail != "" {
			label += strings.Repeat(" ", max(2, min(30, w/2)-lipgloss.Width(label))) + clean(r.detail)
		}
		label = crop(prefix + label)
		if i == m.pos {
			line(focus.Width(w).Render(label))
		} else {
			line(label)
		}
	}
	if len(m.rows) > available {
		line(muted.Render(fmt.Sprintf("%d / %d", m.pos+1, len(m.rows))))
	}
	if m.note != "" {
		text := clean(m.note)
		if lipgloss.Width(text) > w && len(lines)+4 < m.height {
			line(warn.Render(ansi.Truncate(text, w, "")))
			text = ansi.TruncateLeft(text, w, "")
		}
		line(warn.Render(crop(text)))
	}
	hint := tr("↑↓ 选择   Enter 确定   Esc 返回   Q 退出")
	if m.page == "home" {
		hint = "L Language   S " + tr("网络与服务") + "   " + hint
	}
	if m.editing() {
		hint = tr("Enter 保存   Esc 取消")
	} else if m.page == "busy" {
		hint = tr("Esc 取消操作")
	} else if m.page == "versions" {
		hint = tr("↑↓ 选择   PgUp/PgDn 翻页   Enter 确定   Esc 返回")
	}
	line(muted.Render(strings.Repeat("─", w)))
	line(muted.Render(crop(hint)))
	v := tea.NewView("  " + strings.Join(lines, "\n  "))
	v.AltScreen = true
	return v
}

func languageLabel() string {
	if tr("语言") == "Language" {
		return "Language"
	}
	return tr("语言") + " / Language"
}
