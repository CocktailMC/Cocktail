package main

import (
	tea "charm.land/bubbletea/v2"
	"context"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestLifecycle(t *testing.T) {
	t.Setenv("COCKTAIL_DATA_DIR", "")
	ctx := context.Background()
	dir := t.TempDir()
	o := options{dir: dir, action: "install"}
	src := bundle(t)
	src.tag = "v1"
	must(t, install(ctx, o, src))
	must(t, os.Mkdir(filepath.Join(dir, "data"), 0700))
	sentinel := filepath.Join(dir, "data", "store")
	must(t, os.WriteFile(sentinel, []byte("keep"), 0600))
	src.tag = "v2"
	o.action = "upgrade"
	o.upgrade = true
	must(t, install(ctx, o, src))
	o.backup = backups(dir)[0]
	o.action = "rollback"
	must(t, manage(ctx, o))
	app := filepath.Join(dir, "app")
	m, err := metadata(app)
	must(t, err)
	if m.Version != "v1" {
		t.Fatal(m.Version)
	}
	if validBackup(dir, "../app") {
		t.Fatal("accepted path traversal")
	}
	must(t, os.WriteFile(filepath.Join(app, "user.txt"), []byte("mine"), 0600))
	must(t, os.WriteFile(filepath.Join(app, "web", "index.html"), []byte("edited"), 0600))
	o.action = "uninstall"
	must(t, manage(ctx, o))
	if _, err = os.Stat(app); !os.IsNotExist(err) {
		t.Fatal("app not detached")
	}
	if len(backups(dir)) != 1 {
		t.Fatal("backup not preserved")
	}
	left, err := filepath.Glob(filepath.Join(dir, "app-residual-*"))
	must(t, err)
	if len(left) != 1 {
		t.Fatal(left)
	}
	for name, want := range map[string]string{sentinel: "keep", filepath.Join(left[0], "user.txt"): "mine", filepath.Join(left[0], "web", "index.html"): "edited"} {
		got, err := os.ReadFile(name)
		must(t, err)
		if string(got) != want {
			t.Fatal(name)
		}
	}
	if _, err = os.Stat(filepath.Join(left[0], "cocktail-control"+suffix())); !os.IsNotExist(err) {
		t.Fatal("binary not removed")
	}
}

func TestSwapFailureRecovers(t *testing.T) {
	dir := t.TempDir()
	app := filepath.Join(dir, "app")
	must(t, os.Mkdir(app, 0700))
	probe := filepath.Join(app, "probe.txt")
	const want = "old-app\n"
	must(t, os.WriteFile(probe, []byte(want), 0600))
	if err := swap(dir, filepath.Join(dir, "missing"), true, func(string) {}); err == nil {
		t.Fatal("missing stage")
	}
	got, err := os.ReadFile(probe)
	must(t, err)
	if string(got) != want {
		t.Fatalf("restored bytes = %q, want %q", got, want)
	}
	left, err := filepath.Glob(filepath.Join(dir, "app-backup-*"))
	must(t, err)
	if len(left) != 0 {
		t.Fatalf("unexpected backups left after recovery: %v", left)
	}
}

func TestActions(t *testing.T) {
	for _, args := range []string{"uninstall --start", "install --mode source --archive file", "install --source-dir . --version v1", "install --backup x", "install --mode archive", "rollback --version v1", "uninstall --upgrade", "install --mode unknown", "install --version ../other"} {
		if _, err := parse(strings.Fields(args)); err == nil {
			t.Error(args)
		}
	}
	for _, args := range []string{"install --mode source --version main", "install --source-dir .", "--tui", "upgrade --stable", "rollback", "list --stable", "doctor", "uninstall --dry-run", "start", "--upgrade --yes"} {
		_, err := parse(strings.Fields(args))
		must(t, err)
	}
}

func TestUIFlow(t *testing.T) {
	t.Setenv("COCKTAIL_DATA_DIR", "")
	m := newUI(options{dir: t.TempDir()})
	key := func(code rune) { m.Update(tea.KeyPressMsg{Code: code}) }
	key(tea.KeyEnter)
	if m.page != "method" {
		t.Fatal(m.page)
	}
	key(tea.KeyDown)
	key(tea.KeyEnter)
	if m.opts.mode != "source" || m.page != "channel" {
		t.Fatal(m.page)
	}
	key(tea.KeyEsc)
	key(tea.KeyEsc)
	if m.page != "home" {
		t.Fatal(m.page)
	}
	m.opts.action = "uninstall"
	m.open("confirm")
	if m.rows[m.pos].key != "back" {
		t.Fatal("unsafe default")
	}
	m.opts.action = "install"
	m.open("confirm")
	m.toggle()
	if !m.opts.start {
		t.Fatal("start option")
	}
	m.open("versions")
	m.versions = []release{{Tag: "v1"}, {Tag: "v2"}}
	m.open("versions")
	key(tea.KeyDown)
	if m.rows[m.pos].key != "v2" {
		t.Fatal(m.rows)
	}
}

func TestUIMaintenanceOptions(t *testing.T) {
	for pos, action := range map[int]string{4: "rollback", 5: "uninstall"} {
		m := newUI(options{dir: t.TempDir(), mode: "archive", archive: "previous.zip"})
		m.pos = pos
		m.choose()
		if m.cancel != nil {
			m.cancel()
		}
		if m.opts.action != action || m.opts.mode != "download" || m.opts.archive != "" {
			t.Fatalf("invalid maintenance options: %+v", m.opts)
		}
		m.open("confirm")
		if m.rows[m.pos].key != "back" {
			t.Fatalf("%s must default to cancel", action)
		}
	}
}

func TestPermissionRetry(t *testing.T) {
	t.Setenv("COCKTAIL_DATA_DIR", "")
	dir := t.TempDir()
	m := newUI(options{action: "install", dir: dir, mode: "source", version: "v1"})
	m.busy("execute")
	err := directoryError(&os.PathError{Op: "mkdir", Path: dir, Err: os.ErrPermission})
	if !strings.Contains(err.Error(), "--install-dir") {
		t.Fatal(err)
	}
	m.finish(result{id: m.serial, task: "execute", err: err})
	if m.page != "dir" || m.note == "" {
		t.Fatal(m.page, m.note)
	}
	next := filepath.Join(dir, "retry")
	m.prompt.SetValue(next)
	m.submit()
	if m.page != "busy" || m.opts.dir != next || m.opts.version != "v1" {
		t.Fatal(m.page, m.opts)
	}
	src, e := plan(context.Background(), m.opts)
	must(t, e)
	m.finish(result{id: m.serial, task: "plan", src: src})
	if m.page != "confirm" {
		t.Fatal(m.page)
	}
	if _, e = os.Stat(next); !os.IsNotExist(e) {
		t.Fatal("retry wrote before confirmation")
	}
	m.home()
	if m.retryDir {
		t.Fatal("stale retry")
	}
}
