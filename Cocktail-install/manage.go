package main

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"time"
)

type record struct {
	Platform string            `json:"platform"`
	Arch     string            `json:"arch"`
	Origin   string            `json:"origin"`
	Version  string            `json:"version"`
	Hash     string            `json:"sha256,omitempty"`
	Files    map[string]string `json:"files,omitempty"`
}

func (r record) label() string {
	if r.Version != "" {
		return r.Version
	}
	if r.Origin != "" {
		return r.Origin
	}
	return tr("版本未知")
}

func metadata(app string) (record, error) {
	var m record
	fi, err := os.Lstat(app)
	if err != nil {
		return m, err
	}
	if !fi.IsDir() || fi.Mode()&os.ModeSymlink != 0 {
		return m, fmt.Errorf(tr("拒绝操作链接或非目录 %s"), app)
	}
	path := filepath.Join(app, marker)
	info, err := os.Lstat(path)
	if err != nil || !info.Mode().IsRegular() || info.Size() > 8<<20 {
		return m, fmt.Errorf(tr("未托管目录，拒绝修改 %s"), app)
	}
	b, err := os.ReadFile(path)
	if err != nil || json.Unmarshal(b, &m) != nil || m.Platform != platform || m.Arch != arch {
		return m, fmt.Errorf(tr("无效或不同平台的安装标记 %s"), path)
	}
	return m, nil
}

func fileHash(path string) (string, error) {
	f, err := os.Open(path)
	if err != nil {
		return "", err
	}
	defer f.Close()
	h := sha256.New()
	_, err = io.Copy(h, f)
	return hex.EncodeToString(h.Sum(nil)), err
}
func register(app string, s source) error {
	m := record{platform, arch, s.name, s.tag, s.hash, map[string]string{}}
	err := filepath.WalkDir(app, func(path string, d fs.DirEntry, err error) error {
		if err != nil || d.IsDir() {
			return err
		}
		if !d.Type().IsRegular() {
			return fmt.Errorf(tr("非普通文件：%s"), path)
		}
		rel, err := filepath.Rel(app, path)
		if err != nil {
			return err
		}
		hash, err := fileHash(path)
		m.Files[filepath.ToSlash(rel)] = hash
		return err
	})
	if err != nil {
		return err
	}
	b, err := json.MarshalIndent(m, "", "  ")
	if err != nil {
		return err
	}
	if len(b) > 8<<20 {
		return errors.New(tr("安装清单过大"))
	}
	return os.WriteFile(filepath.Join(app, marker), b, 0644)
}
func backups(dir string) []string {
	var list []string
	items, _ := os.ReadDir(dir)
	for _, d := range items {
		if !d.IsDir() || !strings.HasPrefix(d.Name(), "app-backup-") {
			continue
		}
		if _, err := metadata(filepath.Join(dir, d.Name())); err == nil {
			list = append(list, d.Name())
		}
	}
	sort.Sort(sort.Reverse(sort.StringSlice(list)))
	return list
}
func acquire(dir string) (func(), error) {
	lock := filepath.Join(dir, ".cocktail-install.lock")
	if err := os.Mkdir(lock, 0700); err != nil {
		return nil, fmt.Errorf(tr("无法获取安装锁 %s：%w"), lock, err)
	}
	return func() { os.Remove(lock) }, nil
}
func swap(dir, next string, exists bool, log func(string)) error {
	app := filepath.Join(dir, "app")
	old := filepath.Join(dir, "app-backup-"+time.Now().Format("20060102-150405.000000000"))
	if exists {
		if err := os.Rename(app, old); err != nil {
			return fmt.Errorf(tr("请先停止服务：%w"), err)
		}
		log(tr("旧程序") + "  " + old)
	}
	if err := os.Rename(next, app); err != nil {
		if exists {
			if back := os.Rename(old, app); back != nil {
				return fmt.Errorf(tr("部署失败：%v，旧程序位于 %s，恢复失败：%w"), err, old, back)
			}
		}
		return err
	}
	return nil
}

func manage(ctx context.Context, o options) error {
	release, err := acquire(o.dir)
	if err != nil {
		return err
	}
	defer release()
	if e := checkStopped(o.dir, o.action == "uninstall"); e != nil {
		return e
	}
	existing, err := check(o)
	if err != nil {
		return err
	}
	if err = ctx.Err(); err != nil {
		return err
	}
	if o.action == "rollback" {
		if !validBackup(o.dir, o.backup) {
			return errors.New(tr("备份不存在或已变更"))
		}
		if registered(o.dir) {
			if _, e := os.Stat(filepath.Join(o.dir, o.backup, "cocktail-host"+suffix())); e != nil {
				return errors.New(tr("请先移除系统服务"))
			}
		}
		return swap(o.dir, filepath.Join(o.dir, o.backup), existing, o.log)
	}
	if o.action != "uninstall" || !existing {
		return errors.New(tr("未找到已托管的安装"))
	}
	app := filepath.Join(o.dir, "app")
	m, err := metadata(app)
	if err != nil {
		return err
	}
	// Detach before removing anything. Never recurse through a manifest path.
	saved := filepath.Join(o.dir, "app-residual-"+time.Now().Format("20060102-150405.000000000"))
	if err = os.Rename(app, saved); err != nil {
		return fmt.Errorf(tr("无法卸载，请停服后重试：%w"), err)
	}
	if len(m.Files) > 0 {
		var dirs []string
		err = filepath.WalkDir(saved, func(p string, d fs.DirEntry, e error) error {
			if e != nil {
				return e
			}
			if d.IsDir() {
				dirs = append(dirs, p)
				return nil
			}
			if !d.Type().IsRegular() {
				return nil
			}
			rel, e := filepath.Rel(saved, p)
			if e != nil {
				return e
			}
			want := m.Files[filepath.ToSlash(rel)]
			if want == "" {
				return nil
			}
			got, e := fileHash(p)
			if e != nil {
				return e
			}
			if got == want {
				return os.Remove(p)
			}
			return nil
		})
		if err != nil {
			return fmt.Errorf(tr("程序已移出，剩余文件保存在 %s：%w"), saved, err)
		}
		if err = os.Remove(filepath.Join(saved, marker)); err != nil {
			return err
		}
		for i := len(dirs) - 1; i >= 0; i-- {
			os.Remove(dirs[i])
		} // Only empty directories.
	}
	if _, err := os.Stat(saved); err == nil {
		o.log(tr("未跟踪、修改过或旧版本的文件保留在") + " " + saved)
	}
	o.log(tr("已卸载当前程序，保留业务数据与历史备份。"))
	return nil
}

func validBackup(dir, name string) bool {
	if filepath.Base(name) != name || !strings.HasPrefix(name, "app-backup-") {
		return false
	}
	path := filepath.Join(dir, name)
	if _, err := metadata(path); err != nil {
		return false
	}
	if _, err := os.Lstat(filepath.Join(path, "data")); !os.IsNotExist(err) {
		return false
	}
	return validateApp(path) == nil && verifyInstaller(filepath.Join(path, "cocktail-host"+suffix())) == nil
}

func validateApp(app string) error {
	for _, file := range []string{"cocktail-control" + suffix(), "cocktail-init" + suffix(), "cocktail-runtime" + suffix(), "web/index.html"} {
		info, err := os.Lstat(filepath.Join(app, file))
		if err != nil || !info.Mode().IsRegular() || info.Size() == 0 {
			return fmt.Errorf(tr("缺少有效的 %s"), file)
		}
	}
	return verifyBundle(app)
}
func suffix() string {
	if platform == "windows" {
		return ".exe"
	}
	return ""
}
