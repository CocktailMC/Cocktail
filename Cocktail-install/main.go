package main

import (
	"bufio"
	"context"
	"errors"
	"flag"
	"fmt"
	"io"
	"os"

	"path/filepath"
	"regexp"
	"runtime"
	"strings"
)

const platform = runtime.GOOS
const marker = ".cocktail-install.json"

var arch = map[string]string{"amd64": "x86_64", "arm64": "aarch64"}[runtime.GOARCH]

type options struct {
	bind                             string
	action, mode, sourceDir, backup  string
	tui                              bool
	notify                           func(string)
	dir, version, archive, hash      string
	stable, yes, start, dry, upgrade bool
}

func defaultDir() string {
	if platform == "windows" {
		if v := os.Getenv("LOCALAPPDATA"); v != "" {
			return filepath.Join(v, "Cocktail")
		}
	}
	home, err := os.UserHomeDir()
	if err != nil {
		return ""
	}
	return filepath.Join(home, ".local", "opt", "cocktail")
}

func parse(args []string) (options, error) {
	o := options{action: "install"}
	args, langErr := parseLanguage(args)
	o.tui = len(args) == 0
	if langErr != nil {
		return o, langErr
	}
	if len(args) > 0 && !strings.HasPrefix(args[0], "-") {
		o.action = args[0]
		args = args[1:]
	}
	f := flag.NewFlagSet("Cocktail-install", flag.ContinueOnError)
	f.Usage = func() {
		fmt.Fprintln(f.Output(), "Cocktail-install  ·  Windows / Linux\n\nCocktail-install [install|upgrade|uninstall|rollback|status|start|list|doctor|network|background|stop|restart|service-install|service-remove] [--lang CODE] [...]\n"+tr("无参数打开 TUI。默认选择最新公开版本（含预发布），安装前确认。"))
		f.PrintDefaults()
		fmt.Fprintln(f.Output(), "\n"+tr("示例")+"  Cocktail-install --version v26Q4.08.AT.01 --start\n      Cocktail-install --archive FILE --sha256 HEX --yes")
	}
	f.StringVar(&o.bind, "bind", "", tr("监听地址")+" (network --bind 127.0.0.1:11011)")
	f.String("lang", "auto", tr("语言")+" · "+strings.Join(codes[:], ", "))
	f.BoolVar(&o.tui, "tui", o.tui, tr("打开交互式管理菜单"))
	f.StringVar(&o.mode, "mode", "", tr("download 预编译包、source 源码编译、archive 本地包"))
	f.StringVar(&o.sourceDir, "source-dir", "", tr("编译本地 Cocktail 工作区"))
	f.StringVar(&o.backup, "backup", "", tr("回滚到指定备份目录名，默认最近一次"))
	f.StringVar(&o.dir, "install-dir", defaultDir(), tr("安装根目录"))
	f.StringVar(&o.version, "version", "", tr("指定发布标签，例如 v26Q4.08.AT.01"))
	f.BoolVar(&o.stable, "stable", false, tr("仅选择正式版"))
	f.StringVar(&o.archive, "archive", "", tr("本地 ZIP 或 tar.gz（不访问网络）"))
	f.StringVar(&o.hash, "sha256", "", tr("本地包的 SHA-256"))
	f.BoolVar(&o.dry, "dry-run", false, tr("只显示计划，不下载安装包、不写入安装目录"))
	f.BoolVar(&o.yes, "yes", false, tr("跳过交互确认"))
	f.BoolVar(&o.upgrade, "upgrade", false, tr("允许更新已有托管安装，保留旧程序目录"))
	f.BoolVar(&o.start, "start", false, tr("安装后在前台启动服务"))
	if err := f.Parse(args); err != nil {
		return o, err
	}
	if f.NArg() != 0 || strings.TrimSpace(o.dir) == "" {
		return o, errors.New(tr("参数或安装目录无效，请查看 --help"))
	}
	switch o.action {
	case "upgrade":
		o.upgrade = true
	case "install", "status", "uninstall", "rollback", "doctor", "list", "start", "network", "background", "stop", "restart", "service-install", "service-remove":
	default:
		return o, fmt.Errorf(tr("未知操作 %q"), o.action)
	}
	if o.bind != "" {
		if o.action != "network" {
			return o, errors.New("network --bind IP:PORT")
		}
		var e error
		o.bind, e = validBind(o.bind)
		if e != nil {
			return o, e
		}
	}
	if o.upgrade && o.action == "install" {
		o.action = "upgrade"
	}
	if o.mode == "" {
		o.mode = "download"
		if o.archive != "" {
			o.mode = "archive"
		}
		if o.sourceDir != "" {
			o.mode = "source"
		}
	}
	if o.action != "install" && o.action != "upgrade" {
		if o.upgrade || o.archive != "" || o.sourceDir != "" || o.hash != "" || o.version != "" || o.mode != "download" || o.start || (o.stable && o.action != "list") {
			return o, errors.New(tr("当前操作不接受安装参数"))
		}
	}
	if o.backup != "" && o.action != "rollback" {
		return o, errors.New(tr("--backup 仅用于 rollback"))
	}
	if o.action == "rollback" || o.action == "uninstall" {
		o.upgrade = true
	}
	if o.version != "" && o.version != "main" && !strings.HasPrefix(o.version, "v") {
		o.version = "v" + o.version
	}
	var err error
	o.dir, err = filepath.Abs(o.dir)
	if err != nil {
		return o, err
	}
	if o.sourceDir != "" {
		o.sourceDir, err = filepath.Abs(o.sourceDir)
		if err != nil {
			return o, err
		}
	}
	if o.tui && (o.action != "install" || o.dry || o.yes || o.version != "" || o.archive != "" || o.hash != "" || o.stable || o.sourceDir != "" || o.mode != "download") {
		return o, errors.New(tr("--tui 仅配合 --install-dir 或 --start 使用，请在界面内选择操作和来源"))
	}
	if !o.tui {
		err = o.validate()
	}
	return o, err
}

func (o options) validate() error {
	if o.mode != "download" && o.mode != "archive" && o.mode != "source" {
		return errors.New(tr("安装方式须为 download、source 或 archive"))
	}
	if (o.mode == "archive") != (o.archive != "") || o.archive != "" && (o.version != "" || o.stable || !validHash(o.hash)) || o.archive == "" && o.hash != "" {
		return errors.New(tr("离线安装需同时指定 --archive 和 --sha256，不能指定在线版本"))
	}
	if o.sourceDir != "" && (o.mode != "source" || o.version != "" || o.stable) {
		return errors.New(tr("本地源码与其他来源或版本互斥"))
	}
	if o.stable && o.version != "" {
		return errors.New(tr("请在 --stable 和 --version 中选择一种"))
	}
	if o.version != "" && !(o.version == "main" && o.mode == "source") && !regexp.MustCompile("^[vV][0-9A-Za-z][0-9a-zA-Z.+_-]*$").MatchString(o.version) {
		return errors.New(tr("版本标签无效"))
	}
	return nil
}

func (o options) log(msg string) {
	if o.notify != nil {
		o.notify(msg)
	} else {
		fmt.Println(msg)
	}
}

func launcher() (string, string) {
	if platform == "windows" {
		return "Start-Cocktail.cmd", "@echo off\r\nsetlocal DisableDelayedExpansion\r\ncd /d \"%~dp0..\" || exit /b 1\r\n\"%~dp0cocktail-host.exe\" start --install-dir \"%CD%\" %*\r\n"
	}
	return "start-cocktail.sh", `#!/bin/sh
set -eu
APP=$(CDPATH= cd "$(dirname "$0")" && pwd)
cd "$APP/.."
exec "$APP/cocktail-host" start --install-dir "$PWD" "$@"
`
}

func check(o options) (bool, error) {
	app := filepath.Join(o.dir, "app")
	data := strings.TrimSpace(os.Getenv("COCKTAIL_DATA_DIR"))
	if data == "" {
		data = "data"
	}
	if !filepath.IsAbs(data) {
		data = filepath.Join(o.dir, data)
	}
	if rel, err := filepath.Rel(app, data); err == nil && filepath.IsLocal(rel) {
		return false, errors.New(tr("数据目录不能位于 app 内"))
	}
	for _, name := range []string{".app-previous", "app/data"} {
		if _, err := os.Lstat(filepath.Join(o.dir, name)); !os.IsNotExist(err) {
			return false, fmt.Errorf(tr("请先检查并迁移 %s，安装已中止"), name)
		}
	}
	fi, err := os.Lstat(app)
	if os.IsNotExist(err) {
		return false, nil
	}
	if err != nil {
		return false, err
	}
	if !fi.IsDir() || fi.Mode()&os.ModeSymlink != 0 {
		return false, fmt.Errorf(tr("拒绝操作链接或非目录 %s"), app)
	}
	if _, err := metadata(app); err != nil {
		return false, err
	}
	if !o.upgrade {
		return false, errors.New(tr("检测到已有安装，请先停止服务并备份数据，再使用 --upgrade"))
	}
	return true, nil
}

type installPermissionError struct{ cause error }

func (e *installPermissionError) Error() string {
	return tr("无法写入安装目录，请更改为当前账户可写的位置（命令行使用 --install-dir）。") + " " + e.cause.Error()
}
func (e *installPermissionError) Unwrap() error { return e.cause }

func directoryError(err error) error {
	if errors.Is(err, os.ErrPermission) {
		return &installPermissionError{err}
	}
	return err
}

func install(ctx context.Context, o options, s source) error {
	if err := os.MkdirAll(o.dir, 0755); err != nil {
		return directoryError(err)
	}
	unlock, err := acquire(o.dir)
	if err != nil {
		return directoryError(err)
	}
	defer unlock()
	existing, err := check(o)
	if err != nil {
		return directoryError(err)
	}
	work, err := os.MkdirTemp(o.dir, ".cocktail-stage-")
	if err != nil {
		return directoryError(err)
	}
	defer os.RemoveAll(work)
	stage := filepath.Join(work, "app")
	if o.mode == "source" {
		return errors.New("signed releases required: build and sign a package first, then use --archive")
	} else {
		file := filepath.Join(work, "bundle")
		o.log("[1/3] " + tr("读取安装包并核对 SHA-256"))
		if err = s.fetch(ctx, file, o.log); err != nil {
			return err
		}
		o.log("[2/3] " + tr("解包并检查服务程序与管理端"))
		if err = unpack(file, stage, platform); err != nil {
			return err
		}
	}
	if err = hostCopy(filepath.Join(stage, "cocktail-host"+suffix())); err != nil {
		return err
	}
	name, body := launcher()
	if err = os.WriteFile(filepath.Join(stage, name), []byte(body), 0755); err != nil {
		return err
	}
	if err = validateApp(stage); err != nil {
		return err
	}
	if err = register(stage, s); err != nil {
		return err
	}
	if err = ctx.Err(); err != nil {
		return err
	}
	if now, err := check(o); err != nil {
		return err
	} else if now != existing {
		return errors.New(tr("部署期间安装目录发生变更"))
	}
	if o.mode == "source" {
		o.log("[4/4] " + tr("部署程序"))
	} else {
		o.log("[3/3] " + tr("部署程序"))
	}
	if err = checkStopped(o.dir, false); err != nil {
		return err
	}
	return swap(o.dir, stage, existing, o.log)
}

func plan(ctx context.Context, o options) (source, error) {
	if isOperation(o.action) {
		if o.action == "network" {
			v, e := validBind(o.bind)
			return source{name: v}, e
		}
		return source{name: serviceName(o.dir) + " · " + actionName(o.action)}, nil
	}
	if e := checkStopped(o.dir, o.action == "uninstall"); e != nil {
		return source{}, e
	}
	if err := o.validate(); err != nil {
		return source{}, err
	}
	exists, err := check(o)
	if err != nil {
		return source{}, err
	}
	switch o.action {
	case "uninstall":
		if !exists {
			return source{}, errors.New(tr("未找到已托管的安装"))
		}
		return source{name: tr("卸载程序") + " · " + tr("保留数据和历史备份")}, nil
	case "rollback":
		if !validBackup(o.dir, o.backup) {
			return source{}, errors.New(tr("找不到可用的程序备份"))
		}
		m, _ := metadata(filepath.Join(o.dir, o.backup))
		return source{name: o.backup, tag: m.label()}, nil
	case "upgrade":
		if !exists {
			return source{}, errors.New(tr("这里还没有程序，请选择安装或更改安装目录。"))
		}
	case "install":
	default:
		return source{}, errors.New(tr("无效操作"))
	}
	if o.mode == "source" {
		if o.sourceDir != "" {
			for _, f := range []string{"Cargo.toml", "Cargo.lock", "admin/package-lock.json"} {
				if _, err := os.Stat(filepath.Join(o.sourceDir, f)); err != nil {
					return source{}, err
				}
			}
			return source{name: "local: " + o.sourceDir}, nil
		}
		tag := o.version
		if tag == "" {
			items, err := catalog(ctx, o.stable)
			if err != nil {
				return source{}, err
			}
			tag = items[0].Tag
		}
		if !regexp.MustCompile("^(main|v[0-9A-Za-z][0-9a-zA-Z.+_-]*)$").MatchString(tag) {
			return source{}, errors.New(tr("版本标签无效"))
		}
		return source{name: "GitHub: " + tag, tag: tag}, nil
	}
	return resolve(ctx, o)
}

func execute(ctx context.Context, o options, s source) error {
	if isOperation(o.action) {
		return operate(ctx, o)
	}
	if o.action == "uninstall" || o.action == "rollback" {
		return manage(ctx, o)
	}
	return install(ctx, o, s)
}

func status(dir string) []string {
	lines := []string{tr("位置") + "  " + dir, bindInfo(dir), serviceInfo(dir)}
	r, err := metadata(filepath.Join(dir, "app"))
	if os.IsNotExist(err) {
		lines = append(lines, tr("尚未安装"))
	} else if err != nil {
		lines = append(lines, err.Error())
	} else {
		lines = append(lines, tr("版本")+"  "+r.label(), tr("来源")+"  "+displayOrigin(r.Origin))
	}
	for _, name := range backups(dir) {
		m, _ := metadata(filepath.Join(dir, name))
		lines = append(lines, name+"  "+m.label())
	}
	return lines
}

func run() error {
	o, err := parse(os.Args[1:])
	if err != nil {
		return err
	}
	if arch == "" || (platform != "windows" && platform != "linux") {
		return fmt.Errorf(tr("不支持 %s/%s"), platform, runtime.GOARCH)
	}
	if o.tui || len(os.Args) == 1 {
		return runUI(o)
	}
	ctx := context.Background()
	switch o.action {
	case "network":
		if o.bind == "" {
			fmt.Println(bindInfo(o.dir))
			return nil
		}
	case "doctor":
		fmt.Println(strings.Join(toolReport(), "\n"))
		return nil
	case "status":
		fmt.Println(strings.Join(status(o.dir), "\n"))
		return nil
	case "start":
		if o.dry {
			fmt.Println(tr("启动目录"), o.dir)
			return nil
		}
		return startApp(o)
	case "list":
		list, err := catalog(ctx, o.stable)
		if err != nil {
			return err
		}
		for _, r := range list {
			fmt.Println(r.describe())
		}
		return nil
	case "rollback":
		if o.backup == "" {
			if items := backups(o.dir); len(items) > 0 {
				o.backup = items[0]
			}
		}
	}
	s, err := plan(ctx, o)
	if err != nil {
		return err
	}
	fmt.Println("Cocktail Manager ·", platform, arch, "·", actionName(o.action))
	fmt.Println(displayOrigin(s.name))
	if o.action == "network" && external(o.bind) {
		fmt.Println(tr("非本机监听，HTTP 未加密，请限制访问"))
	}
	if o.action == "service-install" {
		fmt.Println(serviceHint())
	}
	if s.hash != "" {
		fmt.Println("SHA-256 ", s.hash)
	}
	fmt.Println(tr("安装根目录"), o.dir)
	if o.upgrade {
		fmt.Println(tr("请先停止服务并备份数据。程序备份不包含数据库。"))
	}
	if o.mode == "source" {
		fmt.Println(tr("编译将运行源码中的构建脚本，请确认来源可信。"))
	}
	if o.dry {
		return nil
	}
	if !o.yes {
		fmt.Print(tr("确认执行？") + " [y/N] ")
		answer, e := bufio.NewReader(os.Stdin).ReadString('\n')
		if e != nil && e != io.EOF {
			return e
		}
		switch strings.ToLower(strings.TrimSpace(answer)) {
		case "y", "yes":
		default:
			return errors.New(tr("已取消"))
		}
	}
	if err = execute(ctx, o, s); err != nil {
		return err
	}
	if isOperation(o.action) {
		fmt.Println(operationResult(o))
		return nil
	}
	if o.action == "uninstall" {
		return nil
	}
	name, _ := launcher()
	fmt.Println(tr("完成。启动脚本："), filepath.Join(o.dir, "app", name))
	if !o.start {
		return nil
	}
	return startApp(o)
}
func startApp(o options) error {
	cmd, err := appCommand(o.dir)
	if err != nil {
		return err
	}
	lock, err := runtimeLock(o.dir)
	if err != nil {
		return err
	}
	defer lock.Close()
	os.Remove(filepath.Join(o.dir, ".cocktail-background"))
	bind, _ := currentBind(o.dir)
	cmd.Stdin = os.Stdin
	cmd.Stdout = os.Stdout
	cmd.Stderr = os.Stderr
	fmt.Println(tr("前台启动") + " http://" + bind)
	return cmd.Run()
}

func main() {
	exe, err := os.Executable()
	if err == nil {
		err = verifyInstaller(exe)
	}
	if err != nil {
		fmt.Fprintln(os.Stderr, "Cocktail: refusing unsigned installer/host:", err)
		os.Exit(78)
	}
	if ok, e := specialHost(); ok {
		if e != nil {
			fmt.Fprintln(os.Stderr, e)
			os.Exit(1)
		}
		return
	}
	if err := run(); err != nil && !errors.Is(err, flag.ErrHelp) {
		fmt.Fprintln(os.Stderr, "Cocktail-install:", err)
		os.Exit(1)
	}
}
