package main

import (
	"bufio"
	"context"
	"errors"
	"flag"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"runtime"
	"strings"
)

const platform = runtime.GOOS
const marker = ".cocktail-install.json"

var arch = map[string]string{"amd64": "x86_64", "arm64": "aarch64"}[runtime.GOARCH]

type options struct {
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
	if len(args) > 0 && !strings.HasPrefix(args[0], "-") {
		o.action = args[0]
		args = args[1:]
	}
	f := flag.NewFlagSet("Cocktail-install", flag.ContinueOnError)
	f.Usage = func() {
		fmt.Fprintln(f.Output(), "Cocktail-install  ·  Windows / Linux 便携安装器\n\n用法：Cocktail-install [install|upgrade|uninstall|rollback|status|start|list|doctor] [选项]\n无参数打开交互式 TUI。\n默认选择最新公开版本（含预发布），安装前显示摘要并等待确认。")
		f.PrintDefaults()
		fmt.Fprintln(f.Output(), "\n示例：Cocktail-install --version v26Q4.08.AT.01 --start\n      Cocktail-install --archive FILE --sha256 HEX --yes")
	}
	f.BoolVar(&o.tui, "tui", false, "打开交互式管理菜单")
	f.StringVar(&o.mode, "mode", "", "download 预编译包、source 源码编译、archive 本地包")
	f.StringVar(&o.sourceDir, "source-dir", "", "编译本地 Cocktail 工作区")
	f.StringVar(&o.backup, "backup", "", "回滚到指定备份目录名，默认最近一次")
	f.StringVar(&o.dir, "install-dir", defaultDir(), "安装根目录")
	f.StringVar(&o.version, "version", "", "指定发布标签，例如 v26Q4.08.AT.01")
	f.BoolVar(&o.stable, "stable", false, "仅选择正式版")
	f.StringVar(&o.archive, "archive", "", "本地 ZIP 或 tar.gz（不访问网络）")
	f.StringVar(&o.hash, "sha256", "", "本地包的 SHA-256")
	f.BoolVar(&o.dry, "dry-run", false, "只显示计划，不下载安装包、不写入安装目录")
	f.BoolVar(&o.yes, "yes", false, "跳过交互确认")
	f.BoolVar(&o.upgrade, "upgrade", false, "允许更新已有托管安装，保留旧程序目录")
	f.BoolVar(&o.start, "start", false, "安装后在前台启动服务")
	if err := f.Parse(args); err != nil {
		return o, err
	}
	if f.NArg() != 0 || strings.TrimSpace(o.dir) == "" {
		return o, fmt.Errorf("参数或安装目录无效，请查看 --help")
	}
	switch o.action {
	case "upgrade":
		o.upgrade = true
	case "install", "status", "uninstall", "rollback", "doctor", "list", "start":
	default:
		return o, fmt.Errorf("未知操作 %q", o.action)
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
			return o, fmt.Errorf("当前操作不接受安装参数")
		}
	}
	if o.backup != "" && o.action != "rollback" {
		return o, fmt.Errorf("--backup 仅用于 rollback")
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
		return o, errors.New("--tui 仅配合 --install-dir 或 --start 使用，请在界面内选择操作和来源")
	}
	if !o.tui {
		err = o.validate()
	}
	return o, err
}

func (o options) validate() error {
	if o.mode != "download" && o.mode != "archive" && o.mode != "source" {
		return errors.New("安装方式须为 download、source 或 archive")
	}
	if (o.mode == "archive") != (o.archive != "") || o.archive != "" && (o.version != "" || o.stable || !validHash(o.hash)) || o.archive == "" && o.hash != "" {
		return errors.New("离线安装需同时指定 --archive 和 --sha256，不能指定在线版本")
	}
	if o.sourceDir != "" && (o.mode != "source" || o.version != "" || o.stable) {
		return errors.New("本地源码与其他来源或版本互斥")
	}
	if o.stable && o.version != "" {
		return errors.New("请在 --stable 和 --version 中选择一种")
	}
	if o.version != "" && !(o.version == "main" && o.mode == "source") && !regexp.MustCompile("^[vV][0-9A-Za-z][0-9a-zA-Z.+_-]*$").MatchString(o.version) {
		return fmt.Errorf("版本标签无效")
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
		return "Start-Cocktail.cmd", "@echo off\r\nsetlocal DisableDelayedExpansion\r\ncd /d \"%~dp0..\" || exit /b 1\r\nset \"COCKTAIL_WEB_ROOT=%~dp0web\"\r\nif not defined COCKTAIL_BIND set \"COCKTAIL_BIND=127.0.0.1:11011\"\r\n\"%~dp0cocktail-control.exe\" %*\r\n"
	}
	return "start-cocktail.sh", `#!/bin/sh
set -eu
APP=$(CDPATH= cd "$(dirname "$0")" && pwd)
cd "$APP/.."
export COCKTAIL_WEB_ROOT="$APP/web"
export COCKTAIL_BIND="${COCKTAIL_BIND:-127.0.0.1:11011}"
exec "$APP/cocktail-control" "$@"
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
		return false, fmt.Errorf("数据目录不能位于 app 内")
	}
	for _, name := range []string{".app-previous", "app/data"} {
		if _, err := os.Lstat(filepath.Join(o.dir, name)); !os.IsNotExist(err) {
			return false, fmt.Errorf("请先检查并迁移 %s，安装已中止", name)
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
		return false, fmt.Errorf("拒绝替换非目录或链接 %s", app)
	}
	if _, err := metadata(app); err != nil {
		return false, err
	}
	if !o.upgrade {
		return false, fmt.Errorf("检测到已有安装，请先停止服务并备份数据，再使用 --upgrade")
	}
	return true, nil
}

type installPermissionError struct{ cause error }

func (e *installPermissionError) Error() string {
	return "无法写入安装目录，请更改为当前账户可写的位置（命令行使用 --install-dir）。" + e.cause.Error()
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
		if err = o.build(ctx, &s, work, stage); err != nil {
			return err
		}
	} else {
		file := filepath.Join(work, "bundle")
		o.log("[1/3] 读取安装包并核对 SHA-256")
		if err = s.fetch(ctx, file, o.log); err != nil {
			return err
		}
		o.log("[2/3] 解包并检查服务程序与管理端")
		if err = unpack(file, stage, platform); err != nil {
			return err
		}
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
		return errors.New("部署期间安装目录发生变更")
	}
	if o.mode == "source" {
		o.log("[4/4] 部署程序")
	} else {
		o.log("[3/3] 部署程序")
	}
	return swap(o.dir, stage, existing, o.log)
}

func plan(ctx context.Context, o options) (source, error) {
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
			return source{}, errors.New("没有可卸载的程序")
		}
		return source{name: "卸载当前程序，保留数据和备份"}, nil
	case "rollback":
		if !validBackup(o.dir, o.backup) {
			return source{}, errors.New("找不到可用的程序备份")
		}
		m, _ := metadata(filepath.Join(o.dir, o.backup))
		return source{name: o.backup, tag: m.label()}, nil
	case "upgrade":
		if !exists {
			return source{}, errors.New("该目录尚未安装，请选择安装")
		}
	case "install":
	default:
		return source{}, errors.New("无效操作")
	}
	if o.mode == "source" {
		if o.sourceDir != "" {
			for _, f := range []string{"Cargo.toml", "Cargo.lock", "admin/package-lock.json"} {
				if _, err := os.Stat(filepath.Join(o.sourceDir, f)); err != nil {
					return source{}, err
				}
			}
			return source{name: "本地源码 " + o.sourceDir}, nil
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
			return source{}, errors.New("源码版本格式不受支持")
		}
		return source{name: "GitHub 源码 " + tag, tag: tag}, nil
	}
	return resolve(ctx, o)
}

func execute(ctx context.Context, o options, s source) error {
	if o.action == "uninstall" || o.action == "rollback" {
		return manage(ctx, o)
	}
	return install(ctx, o, s)
}

func status(dir string) []string {
	lines := []string{"目录  " + dir}
	r, err := metadata(filepath.Join(dir, "app"))
	if os.IsNotExist(err) {
		lines = append(lines, "尚未安装")
	} else if err != nil {
		lines = append(lines, err.Error())
	} else {
		lines = append(lines, "版本  "+r.label(), "来源  "+r.Origin)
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
		return fmt.Errorf("不支持 %s/%s", platform, runtime.GOARCH)
	}
	if o.tui || len(os.Args) == 1 {
		return runUI(o)
	}
	ctx := context.Background()
	switch o.action {
	case "doctor":
		fmt.Println(strings.Join(toolReport(), "\n"))
		return nil
	case "status":
		fmt.Println(strings.Join(status(o.dir), "\n"))
		return nil
	case "start":
		if o.dry {
			fmt.Println("启动目录", o.dir)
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
	fmt.Println("Cocktail Manager ·", platform, arch, "·", o.action)
	fmt.Println(s.name)
	if s.hash != "" {
		fmt.Println("SHA-256 ", s.hash)
	}
	fmt.Println("安装目录", o.dir)
	if o.upgrade {
		fmt.Println("请先停止服务并备份数据。程序备份不包含数据库。")
	}
	if o.mode == "source" {
		fmt.Println("将执行源码中的构建脚本，请确认来源可信。")
	}
	if o.dry {
		return nil
	}
	if !o.yes {
		fmt.Print("确认执行？[y/N] ")
		answer, e := bufio.NewReader(os.Stdin).ReadString('\n')
		if e != nil && e != io.EOF {
			return e
		}
		switch strings.ToLower(strings.TrimSpace(answer)) {
		case "y", "yes":
		default:
			return errors.New("已取消")
		}
	}
	if err = execute(ctx, o, s); err != nil {
		return err
	}
	if o.action == "uninstall" {
		return nil
	}
	name, _ := launcher()
	fmt.Println("完成。启动脚本：", filepath.Join(o.dir, "app", name))
	if !o.start {
		return nil
	}
	return startApp(o)
}
func startApp(o options) error {
	app := filepath.Join(o.dir, "app")
	if _, err := metadata(app); err != nil {
		return err
	}
	if err := validateApp(app); err != nil {
		return err
	}
	exe := "cocktail-control"
	if platform == "windows" {
		exe += ".exe"
	}
	cmd := exec.Command(filepath.Join(app, exe))
	cmd.Dir = o.dir
	cmd.Env = append(os.Environ(), "COCKTAIL_WEB_ROOT="+filepath.Join(app, "web"))
	bind := os.Getenv("COCKTAIL_BIND")
	if bind == "" {
		bind = "127.0.0.1:11011"
		cmd.Env = append(cmd.Env, "COCKTAIL_BIND="+bind)
	}
	cmd.Stdin = os.Stdin
	cmd.Stdout = os.Stdout
	cmd.Stderr = os.Stderr
	fmt.Println("前台启动：http://" + bind)
	return cmd.Run()
}

func main() {
	if err := run(); err != nil && !errors.Is(err, flag.ErrHelp) {
		fmt.Fprintln(os.Stderr, "Cocktail-install:", err)
		os.Exit(1)
	}
}
