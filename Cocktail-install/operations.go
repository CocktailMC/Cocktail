package main

import (
	"context"
	"crypto/sha256"
	"encoding/json"
	"errors"
	"fmt"
	"net/netip"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"time"
)

const defaultBind = "127.0.0.1:11011"
const bindFile = "cocktail.bind"
const serviceFlag = ".cocktail-service"

func validBind(v string) (string, error) {
	a, e := netip.ParseAddrPort(v)
	if e != nil || a.Port() == 0 || a.Addr().Zone() != "" {
		return "", errors.New(tr("请输入有效 IP 和端口（1–65535）"))
	}
	return a.String(), nil
}
func savedBind(dir string) (string, error) {
	b, e := os.ReadFile(filepath.Join(dir, bindFile))
	if os.IsNotExist(e) {
		return defaultBind, nil
	}
	if e != nil {
		return "", e
	}
	return validBind(strings.TrimSpace(string(b)))
}
func currentBind(dir string) (string, error) {
	if s := os.Getenv("COCKTAIL_BIND"); s != "" {
		return validBind(s)
	}
	return savedBind(dir)
}
func saveBind(dir, value string) error {
	addr, e := validBind(value)
	if e != nil {
		return e
	}
	if e = os.MkdirAll(dir, 0755); e != nil {
		return directoryError(e)
	}
	lock, e := acquire(dir)
	if e != nil {
		return directoryError(e)
	}
	defer lock()
	if fi, err := os.Lstat(filepath.Join(dir, bindFile)); err == nil && !fi.Mode().IsRegular() {
		return fmt.Errorf(tr("非普通文件：%s"), bindFile)
	} else if err != nil && !os.IsNotExist(err) {
		return err
	}
	f, e := os.CreateTemp(dir, ".bind-")
	if e != nil {
		return e
	}
	defer os.Remove(f.Name())
	_, e = fmt.Fprintln(f, addr)
	ce := f.Close()
	if e != nil {
		return e
	}
	if ce != nil {
		return ce
	}
	return os.Rename(f.Name(), filepath.Join(dir, bindFile))
}
func bindInfo(dir string) string {
	a, e := savedBind(dir)
	if e != nil {
		return e.Error()
	}
	if v := os.Getenv("COCKTAIL_BIND"); v != "" {
		a += "  (COCKTAIL_BIND=" + v + ")"
	}
	return tr("监听地址") + "  " + a
}
func external(addr string) bool {
	a, e := netip.ParseAddrPort(addr)
	return e == nil && !a.Addr().IsLoopback()
}

func hostFile(dir string) string { return filepath.Join(dir, "app", "cocktail-host"+suffix()) }
func serviceName(dir string) string {
	if platform == "windows" {
		dir = strings.ToLower(dir)
	}
	return fmt.Sprintf("Cocktail-%x", sha256.Sum256([]byte(filepath.Clean(dir))))[:21]
}
func registered(dir string) bool {
	_, e := os.Lstat(filepath.Join(dir, serviceFlag))
	return !os.IsNotExist(e)
}
func appCommand(dir string) (*exec.Cmd, error) {
	app := filepath.Join(dir, "app")
	if _, e := metadata(app); e != nil {
		return nil, e
	}
	if e := validateApp(app); e != nil {
		return nil, e
	}
	bind, e := currentBind(dir)
	if e != nil {
		return nil, e
	}
	cmd := exec.Command(filepath.Join(app, "cocktail-control"+suffix()))
	cmd.Dir = dir
	cmd.Env = append(os.Environ(), "COCKTAIL_WEB_ROOT="+filepath.Join(app, "web"), "COCKTAIL_BIND="+bind)
	return cmd, nil
}

func hostCopy(path string) error {
	exe, e := os.Executable()
	if e != nil {
		return e
	}
	return copyFile(exe, path, 0755)
}
func ensureHost(dir string) error {
	if _, e := appCommand(dir); e != nil {
		return e
	}
	path := hostFile(dir)
	app := filepath.Dir(path)
	m, e := metadata(app)
	if e != nil {
		return e
	}
	name := filepath.Base(path)
	if fi, err := os.Lstat(path); err == nil {
		if !fi.Mode().IsRegular() {
			return fmt.Errorf(tr("非普通文件：%s"), path)
		}
		hash, err := fileHash(path)
		if err != nil {
			return err
		}
		if m.Files[name] != hash {
			return errors.New(tr("SHA-256 不匹配，已中止安装"))
		}
		return nil
	} else if !os.IsNotExist(err) {
		return err
	}
	// Upgrade pre-service installations without taking ownership of unrelated files.
	if e = hostCopy(path); e != nil {
		return e
	}
	committed := false
	defer func() {
		if !committed {
			os.Remove(path)
		}
	}()
	if m.Files == nil {
		m.Files = map[string]string{}
	}
	m.Files[name], e = fileHash(path)
	if e != nil {
		return e
	}
	b, e := json.MarshalIndent(m, "", "  ")
	if e != nil {
		return e
	}
	if len(b) > 8<<20 {
		return errors.New(tr("安装清单过大"))
	}
	f, e := os.CreateTemp(app, ".host-")
	if e != nil {
		return e
	}
	defer os.Remove(f.Name())
	_, e = f.Write(b)
	ce := f.Close()
	if e != nil {
		return e
	}
	if ce != nil {
		return ce
	}
	if e = os.Chmod(f.Name(), 0644); e != nil {
		return e
	}
	if e = os.Rename(f.Name(), filepath.Join(app, marker)); e != nil {
		return e
	}
	committed = true
	return nil
}
func running(dir string) (bool, error) {
	if _, e := os.Stat(filepath.Join(dir, ".cocktail-running")); os.IsNotExist(e) {
		return false, nil
	}
	lock, e := runtimeLock(dir)
	if errors.Is(e, errRunning) {
		return true, nil
	}
	if e != nil {
		return false, e
	}
	lock.Close()
	return false, nil
}

var errRunning = errors.New("Cocktail is running")

func checkStopped(dir string, remove bool) error {
	if remove && registered(dir) {
		return errors.New(tr("请先移除系统服务"))
	}
	active, e := running(dir)
	if e != nil {
		return e
	}
	if active {
		return errors.New(tr("运行中"))
	}
	return nil
}
func serviceInfo(dir string) string {
	active, e := running(dir)
	if e != nil {
		return e.Error()
	}
	state := tr("已停止")
	if active {
		state = tr("运行中")
	}
	if registered(dir) {
		state += " · " + serviceName(dir)
	}
	return state
}

func waitState(ctx context.Context, dir string, want bool) error {
	timeout := time.NewTimer(30 * time.Second)
	defer timeout.Stop()
	for {
		active, e := running(dir)
		if e != nil {
			return e
		}
		if active == want {
			return nil
		}
		select {
		case <-ctx.Done():
			return ctx.Err()
		case <-timeout.C:
			return errors.New(tr("操作超时，请检查日志"))
		case <-time.After(200 * time.Millisecond):
		}
	}
}
func background(ctx context.Context, dir string) error {
	if e := checkStopped(dir, false); e != nil {
		return e
	}
	if e := ensureHost(dir); e != nil {
		return e
	}
	cmd := exec.Command(hostFile(dir), "background-host")
	cmd.Dir = dir
	detach(cmd)
	if e := cmd.Start(); e != nil {
		return e
	}
	done := make(chan error, 1)
	go func() { done <- cmd.Wait() }()
	for i := 0; i < 100; i++ {
		select {
		case <-ctx.Done():
			return ctx.Err()
		case e := <-done:
			return fmt.Errorf("%s (cocktail.log): %v", tr("操作未完成"), e)
		case <-time.After(100 * time.Millisecond):
			if i >= 9 {
				active, e := running(dir)
				if e != nil {
					return e
				}
				if active {
					return nil
				}
			}
		}
	}
	return errors.New(tr("操作超时，请检查日志"))
}
func stopBackground(ctx context.Context, dir string) error {
	active, e := running(dir)
	if e != nil || !active {
		return e
	}
	if _, e = os.Stat(filepath.Join(dir, ".cocktail-background")); e != nil {
		return errors.New(tr("前台运行") + " · Ctrl+C")
	}
	f, e := os.OpenFile(filepath.Join(dir, ".cocktail-stop"), os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0600)
	if e == nil {
		f.Close()
	} else if !os.IsExist(e) {
		return e
	}
	return waitState(ctx, dir, false)
}
func supervise(dir string, stop <-chan struct{}, ready func()) error {
	cmd, e := appCommand(dir)
	if e != nil {
		return e
	}
	lock, e := runtimeLock(dir)
	if e != nil {
		return e
	}
	defer lock.Close()
	request := filepath.Join(dir, ".cocktail-stop")
	if stop == nil {
		path := filepath.Join(dir, ".cocktail-background")
		f, e := os.OpenFile(path, os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0600)
		if e != nil && !os.IsExist(e) {
			return e
		}
		if e == nil {
			f.Close()
		}
		defer os.Remove(path)
	}
	if e = os.Remove(request); e != nil && !os.IsNotExist(e) {
		return e
	}
	log, e := os.OpenFile(filepath.Join(dir, "cocktail.log"), os.O_CREATE|os.O_APPEND|os.O_WRONLY, 0600)
	if e != nil {
		return e
	}
	defer log.Close()
	cmd.Stdout = log
	cmd.Stderr = log
	prepareChild(cmd)
	if e = cmd.Start(); e != nil {
		return e
	}
	ready()
	done := make(chan error, 1)
	go func() { done <- cmd.Wait() }()
	tick := time.NewTicker(300 * time.Millisecond)
	defer tick.Stop()
	for {
		select {
		case e := <-done:
			return e
		case <-stop:
		case <-tick.C:
			if stop != nil {
				continue
			}
			if _, e := os.Stat(request); e != nil {
				continue
			}
			os.Remove(request)
		}
		interruptChild(cmd)
		select {
		case <-done:
			return nil
		case <-time.After(25 * time.Second):
			_ = cmd.Process.Kill()
			<-done
			return errors.New(tr("操作超时，请检查日志"))
		}
	}
}

func specialHost() (bool, error) {
	if len(os.Args) != 2 || (os.Args[1] != "background-host" && os.Args[1] != "service-host") {
		return false, nil
	}
	exe, e := os.Executable()
	if e != nil {
		return true, e
	}
	dir := filepath.Dir(filepath.Dir(exe))
	if os.Args[1] == "background-host" {
		return true, supervise(dir, nil, func() {})
	}
	return true, serviceHost(dir)
}

func operate(ctx context.Context, o options) error {
	ctx, cancel := context.WithTimeout(ctx, 75*time.Second)
	defer cancel()
	dir := o.dir
	if o.action == "network" {
		return saveBind(dir, o.bind)
	}
	release, e := acquire(dir)
	if e != nil {
		return e
	}
	defer release()
	switch o.action {
	case "service-install":
		if registered(dir) {
			return os.ErrExist
		}
		if e = checkStopped(dir, false); e != nil {
			return e
		}
		if e = ensureHost(dir); e != nil {
			return e
		}
		f, e := os.OpenFile(filepath.Join(dir, serviceFlag), os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0644)
		if e != nil {
			return e
		}
		f.Close()
		if e = systemService(ctx, dir, "install"); e != nil {
			os.Remove(filepath.Join(dir, serviceFlag))
			return e
		}
		return nil
	case "service-remove":
		if !registered(dir) {
			return os.ErrNotExist
		}
		if e = checkStopped(dir, false); e != nil {
			return e
		}
		if e = systemService(ctx, dir, "remove"); e != nil {
			return e
		}
		return os.Remove(filepath.Join(dir, serviceFlag))
	case "background", "stop", "restart":
		if registered(dir) {
			if o.action != "stop" {
				if e = ensureHost(dir); e != nil {
					return e
				}
			}
			op := o.action
			if op == "background" {
				op = "start"
			}
			if e = systemService(ctx, dir, op); e != nil {
				return e
			}
			if e = waitState(ctx, dir, op != "stop"); e != nil {
				return e
			}
			if op != "stop" {
				time.Sleep(time.Second)
				if active, err := running(dir); err != nil {
					return err
				} else if !active {
					return errors.New(tr("操作未完成") + " · cocktail.log")
				}
			}
			return nil
		}
		if o.action != "background" {
			if e = stopBackground(ctx, dir); e != nil || o.action == "stop" {
				return e
			}
		}
		return background(ctx, dir)
	}
	return errors.New(tr("无效操作"))
}
func isOperation(action string) bool {
	switch action {
	case "network", "background", "stop", "restart", "service-install", "service-remove":
		return true
	}
	return false
}
func serviceHint() string {
	if platform == "windows" {
		return tr("需要管理员权限，LocalService 需有安装目录读写权限")
	}
	return tr("systemd 用户服务，登录时自启，开机自启需启用 linger")
}
func operationResult(o options) string {
	if o.action == "network" {
		return bindInfo(o.dir) + " · " + tr("下次启动生效")
	}
	return serviceInfo(o.dir) + " · " + filepath.Join(o.dir, "cocktail.log")
}
