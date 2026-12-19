package main

import (
	"context"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"syscall"
	"time"

	"golang.org/x/sys/windows"
	"golang.org/x/sys/windows/svc"
	"golang.org/x/sys/windows/svc/mgr"
)

func runtimeLock(dir string) (*os.File, error) {
	f, e := os.OpenFile(filepath.Join(dir, ".cocktail-running"), os.O_CREATE|os.O_RDWR, 0600)
	if e != nil {
		return nil, e
	}
	if e = windows.LockFileEx(windows.Handle(f.Fd()), windows.LOCKFILE_EXCLUSIVE_LOCK|windows.LOCKFILE_FAIL_IMMEDIATELY, 0, 1, 0, &windows.Overlapped{}); e != nil {
		f.Close()
		if errors.Is(e, windows.ERROR_LOCK_VIOLATION) {
			return nil, errRunning
		}
		return nil, e
	}
	return f, nil
}
func detach(cmd *exec.Cmd) {
	cmd.SysProcAttr = &syscall.SysProcAttr{CreationFlags: windows.DETACHED_PROCESS, HideWindow: true}
}
func prepareChild(cmd *exec.Cmd) {
	cmd.SysProcAttr = &syscall.SysProcAttr{CreationFlags: windows.CREATE_NEW_CONSOLE, HideWindow: true}
}
func interruptChild(cmd *exec.Cmd) {
	// Target only the private console created for this control process.
	k := windows.NewLazySystemDLL("kernel32.dll")
	ok, _, _ := k.NewProc("AttachConsole").Call(uintptr(cmd.Process.Pid))
	if ok == 0 {
		return
	}
	defer k.NewProc("FreeConsole").Call()
	k.NewProc("SetConsoleCtrlHandler").Call(0, 1)
	k.NewProc("GenerateConsoleCtrlEvent").Call(0, 0)
	time.Sleep(150 * time.Millisecond)
}

type scmHost string

func serviceHost(dir string) error { return svc.Run(serviceName(dir), scmHost(dir)) }
func (h scmHost) Execute(_ []string, requests <-chan svc.ChangeRequest, status chan<- svc.Status) (bool, uint32) {
	status <- svc.Status{State: svc.StartPending, WaitHint: 15000}
	stop := make(chan struct{})
	done := make(chan error, 1)
	go func() {
		done <- supervise(string(h), stop, func() { status <- svc.Status{State: svc.Running, Accepts: svc.AcceptStop | svc.AcceptShutdown} })
	}()
	for {
		select {
		case e := <-done:
			if e != nil {
				return false, 1
			}
			return false, 0
		case req := <-requests:
			switch req.Cmd {
			case svc.Interrogate:
				status <- req.CurrentStatus
			case svc.Stop, svc.Shutdown:
				status <- svc.Status{State: svc.StopPending, WaitHint: 30000}
				close(stop)
				if <-done != nil {
					return false, 1
				}
				return false, 0
			}
		}
	}
}
func systemService(ctx context.Context, dir, op string) error {
	m, e := mgr.Connect()
	if e != nil {
		return fmt.Errorf("SCM: %w", e)
	}
	defer m.Disconnect()
	name := serviceName(dir)
	if op == "install" {
		s, e := m.CreateService(name, hostFile(dir), mgr.Config{DisplayName: "Cocktail Manager (" + name + ")", StartType: mgr.StartAutomatic, ServiceStartName: `NT AUTHORITY\LocalService`}, "service-host")
		if e != nil {
			return e
		}
		return s.Close()
	}
	s, e := m.OpenService(name)
	if e != nil {
		return e
	}
	defer s.Close()
	config, e := s.Config()
	if e != nil {
		return e
	}
	if config.BinaryPathName != syscall.EscapeArg(hostFile(dir))+" service-host" {
		return os.ErrInvalid
	}
	wait := func(state svc.State) error {
		for {
			st, e := s.Query()
			if e != nil {
				return e
			}
			if st.State == state {
				return nil
			}
			if state == svc.Running && st.State == svc.Stopped {
				return fmt.Errorf("SCM %d: %s", st.Win32ExitCode, tr("操作未完成"))
			}
			select {
			case <-ctx.Done():
				return ctx.Err()
			case <-time.After(250 * time.Millisecond):
			}
		}
	}
	if op != "start" {
		st, e := s.Query()
		if e != nil {
			return e
		}
		if st.State != svc.Stopped {
			if _, e = s.Control(svc.Stop); e != nil {
				return e
			}
			if e = wait(svc.Stopped); e != nil {
				return e
			}
		}
		if op == "remove" {
			return s.Delete()
		}
		if op == "stop" {
			return nil
		}
	}
	if e = s.Start(); e != nil {
		return e
	}
	return wait(svc.Running)
}
