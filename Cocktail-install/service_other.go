//go:build !windows

package main

import (
	"context"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"os/signal"
	"path/filepath"
	"strings"
	"syscall"
)

func runtimeLock(dir string) (*os.File, error) {
	f, e := os.OpenFile(filepath.Join(dir, ".cocktail-running"), os.O_CREATE|os.O_RDWR, 0600)
	if e != nil {
		return nil, e
	}
	if e = syscall.Flock(int(f.Fd()), syscall.LOCK_EX|syscall.LOCK_NB); e != nil {
		f.Close()
		if errors.Is(e, syscall.EWOULDBLOCK) {
			return nil, errRunning
		}
		return nil, e
	}
	return f, nil
}
func detach(cmd *exec.Cmd)         { cmd.SysProcAttr = &syscall.SysProcAttr{Setsid: true} }
func prepareChild(cmd *exec.Cmd)   {}
func interruptChild(cmd *exec.Cmd) { _ = cmd.Process.Signal(syscall.SIGTERM) }
func serviceHost(dir string) error {
	signals := make(chan os.Signal, 1)
	signal.Notify(signals, syscall.SIGTERM, os.Interrupt)
	defer signal.Stop(signals)
	stop := make(chan struct{})
	go func() { <-signals; close(stop) }()
	return supervise(dir, stop, func() {})
}
func unitBody(dir string) (string, error) {
	if strings.ContainsAny(dir, "\r\n\x00") {
		return "", os.ErrInvalid
	}
	exe := strings.NewReplacer("\\", "\\\\", "%", "%%", "\"", "\\\"").Replace(hostFile(dir))
	return fmt.Sprintf(`[Unit]
Description=Cocktail Manager (%s)
After=network.target

[Service]
Type=simple
ExecStart=:"%s" service-host
KillMode=mixed
TimeoutStopSec=35
Restart=on-failure
RestartSec=5

[Install]
WantedBy=default.target
`, serviceName(dir), exe), nil
}
func systemService(ctx context.Context, dir, op string) error {
	name := serviceName(dir) + ".service"
	base, e := os.UserConfigDir()
	if e != nil {
		return e
	}
	path := filepath.Join(base, "systemd", "user", name)
	body, e := unitBody(dir)
	if e != nil {
		return e
	}
	ctl := func(a ...string) error {
		cmd := exec.CommandContext(ctx, "systemctl", append([]string{"--user"}, a...)...)
		b, e := cmd.CombinedOutput()
		if e != nil {
			return fmt.Errorf("systemctl --user %s: %w %s", a[0], e, strings.TrimSpace(string(b)))
		}
		return nil
	}
	if op == "install" {
		if e = os.MkdirAll(filepath.Dir(path), 0755); e != nil {
			return e
		}
		f, e := os.OpenFile(path, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0644)
		if e != nil {
			return e
		}
		_, e = f.WriteString(body)
		ce := f.Close()
		if e == nil {
			e = ce
		}
		if e == nil {
			e = ctl("daemon-reload")
		}
		if e == nil {
			e = ctl("enable", name)
		}
		if e != nil {
			os.Remove(path)
			_ = ctl("daemon-reload")
		}
		return e
	}
	current, e := os.ReadFile(path)
	if e != nil {
		return e
	}
	if string(current) != body {
		return fmt.Errorf("%s: %w", path, os.ErrInvalid)
	}
	if op == "remove" {
		if e = ctl("disable", "--now", name); e != nil {
			return e
		}
		if e = os.Remove(path); e != nil {
			return e
		}
		return ctl("daemon-reload")
	}
	return ctl(op, name)
}
