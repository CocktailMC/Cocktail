package main

import (
	"archive/tar"
	"archive/zip"
	"compress/gzip"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"strings"
)

const maxExtracted = 2 << 30

type unpacker struct {
	root, platform string
	remaining      int64
	count          int
}

func (u *unpacker) member(name string, mode os.FileMode, size int64, r io.Reader) error {
	u.count++
	if u.count > 20000 || size < 0 || size > u.remaining {
		return errors.New(tr("安装包条目或大小超限"))
	}
	u.remaining -= size
	name = strings.ReplaceAll(name, "\\", "/")
	name = strings.TrimPrefix(name, "./")
	if mode.IsDir() {
		name = strings.TrimSuffix(name, "/")
		if name == "" {
			return nil
		}
	}
	if strings.Contains(name, ":") || !filepath.IsLocal(name) {
		return fmt.Errorf(tr("不安全的路径 %q"), name)
	}
	for _, part := range strings.Split(name, "/") {
		if part == "" || part == "." || part == ".." || strings.TrimRight(part, " .") != part {
			return fmt.Errorf(tr("不安全的路径 %q"), name)
		}
	}
	if mode.IsDir() {
		return nil
	}
	if !mode.IsRegular() {
		return fmt.Errorf(tr("不支持链接或特殊文件 %q"), name)
	}
	ext := ""
	if u.platform == "linux" {
		name = strings.TrimPrefix(name, "usr/share/cocktail/")
		name = strings.TrimPrefix(name, "usr/bin/")
	} else {
		ext = ".exe"
	}
	binary := false
	for _, base := range []string{"cocktail-control", "cocktail-init", "cocktail-runtime", "cocktail-agent"} {
		if name == base+ext {
			binary = true
		}
	}
	perm := os.FileMode(0644)
	if binary {
		perm = 0755
	} else if !strings.HasPrefix(name, "web/") && !strings.HasPrefix(name, "plugins/") &&
		name != "cocktail.manifest.json" && name != "cocktail.manifest.sig" && name != "cocktail.env.example" {
		return nil
	}
	dest := filepath.Join(u.root, filepath.FromSlash(name))
	if err := os.MkdirAll(filepath.Dir(dest), 0755); err != nil {
		return err
	}
	f, err := os.OpenFile(dest, os.O_WRONLY|os.O_CREATE|os.O_EXCL, perm)
	if err != nil {
		return err
	}
	n, err := io.Copy(f, io.LimitReader(r, size+1))
	closeErr := f.Close()
	if err != nil {
		return err
	}
	if n != size {
		return fmt.Errorf(tr("文件长度不符 %q"), name)
	}
	return closeErr
}

func unpack(src, root, system string) error {
	u := unpacker{root: root, platform: system, remaining: maxExtracted}
	ext := ""
	if system == "windows" {
		ext = ".exe"
		z, err := zip.OpenReader(src)
		if err != nil {
			return err
		}
		defer z.Close()
		for _, f := range z.File {
			r, err := f.Open()
			if err != nil {
				return err
			}
			err = u.member(f.Name, f.Mode(), int64(f.UncompressedSize64), r)
			r.Close()
			if err != nil {
				return err
			}
		}
	} else {
		f, err := os.Open(src)
		if err != nil {
			return err
		}
		defer f.Close()
		gz, err := gzip.NewReader(f)
		if err != nil {
			return err
		}
		defer gz.Close()
		reader := tar.NewReader(gz)
		for {
			h, err := reader.Next()
			if err == io.EOF {
				break
			}
			if err != nil {
				return err
			}
			if h.Typeflag != tar.TypeReg && h.Typeflag != tar.TypeDir {
				return fmt.Errorf(tr("不支持链接或特殊文件 %q"), h.Name)
			}
			if err = u.member(h.Name, h.FileInfo().Mode(), h.Size, reader); err != nil {
				return err
			}
		}
		if n, err := io.Copy(io.Discard, io.LimitReader(gz, 1<<20)); err != nil || n >= 1<<20 {
			return errors.New(tr("gzip 尾部校验失败"))
		}
	}
	for _, name := range []string{"cocktail-control" + ext, "cocktail-init" + ext, "cocktail-runtime" + ext, "web/index.html"} {
		fi, err := os.Stat(filepath.Join(root, name))
		if err != nil || !fi.Mode().IsRegular() || fi.Size() == 0 {
			return fmt.Errorf(tr("缺少有效的 %s"), name)
		}
	}
	return nil
}
