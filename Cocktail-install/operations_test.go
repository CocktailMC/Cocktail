package main

import (
	tea "charm.land/bubbletea/v2"
	"context"
	"os"
	"path/filepath"
	"testing"
)

func TestNetworkSettings(t *testing.T) {
	t.Setenv("COCKTAIL_BIND", "")
	dir := t.TempDir()
	for _, address := range []string{"0.0.0.0:65535", "[::1]:1", "127.0.0.1:9527"} {
		must(t, saveBind(dir, address))
		a, e := currentBind(dir)
		must(t, e)
		if a != address {
			t.Fatal(a)
		}
	}
	for _, v := range []string{"0.0.0.0:0", "127.0.0.1:65536", "localhost:80", "::1:80", "[fe80::1%eth0]:80", "\n", "1.2.3.4:1234&"} {
		if saveBind(dir, v) == nil {
			t.Fatal(v)
		}
	}
	if v, _ := savedBind(dir); v != "127.0.0.1:9527" {
		t.Fatal(v)
	}
	t.Setenv("COCKTAIL_BIND", "[::1]:9999")
	if v, _ := currentBind(dir); v != "[::1]:9999" {
		t.Fatal(v)
	}
	o, e := parse([]string{"network", "--install-dir", dir, "--bind", "127.0.0.1:1234", "--dry-run"})
	must(t, e)
	_, e = plan(context.Background(), o)
	must(t, e)
	if v, _ := savedBind(dir); v != "127.0.0.1:9527" {
		t.Fatal(v)
	}
}
func TestServiceGuard(t *testing.T) {
	dir := t.TempDir()
	lock, e := runtimeLock(dir)
	must(t, e)
	if checkStopped(dir, false) == nil {
		t.Fatal("active")
	}
	must(t, lock.Close())
	must(t, checkStopped(dir, false))
	must(t, os.WriteFile(filepath.Join(dir, serviceFlag), nil, 0600))
	if checkStopped(dir, true) == nil {
		t.Fatal("service")
	}
	if serviceName(dir) == serviceName(filepath.Join(dir, "another")) {
		t.Fatal("service identity")
	}
}
func TestNetworkMenu(t *testing.T) {
	dir := t.TempDir()
	m := newUI(options{dir: dir})
	m.Update(tea.KeyPressMsg{Code: 's', Text: "s"})
	if m.page != "services" {
		t.Fatal(m.page)
	}
	m.choose()
	if m.page != "network" {
		t.Fatal(m.page)
	}
	m.prompt.SetValue("0.0.0.0:8080")
	m.submit()
	src, e := plan(context.Background(), m.opts)
	must(t, e)
	m.finish(result{id: m.serial, task: "plan", src: src})
	if m.page != "confirm" || m.rows[m.pos].key != "back" {
		t.Fatal("external bind must require explicit confirmation")
	}
	if _, e = os.Stat(filepath.Join(dir, bindFile)); !os.IsNotExist(e) {
		t.Fatal(e)
	}
}
