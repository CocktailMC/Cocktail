package main

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"time"
)

func toolNames(remote bool) []string {
	names := []string{"cargo", "rustc", "node", npmName()}
	if remote {
		names = append(names, "git")
	}
	return names
}
func npmName() string {
	if platform == "windows" {
		return "npm.cmd"
	}
	return "npm"
}

func toolReport() []string {
	var lines []string
	for _, name := range toolNames(true) {
		path, err := exec.LookPath(name)
		if err != nil {
			path = tr("未找到")
		}
		lines = append(lines, fmt.Sprintf("%-10s %s", name, path))
	}
	return lines
}

type buildOutput struct {
	log  func(string)
	tail string
}

func (b *buildOutput) Write(p []byte) (int, error) {
	for _, line := range strings.FieldsFunc(string(p), func(c rune) bool { return c == '\r' || c == '\n' }) {
		if line = strings.TrimSpace(line); line != "" {
			b.tail = line
			b.log(line)
		}
	}
	return len(p), nil
}
func (o options) command(ctx context.Context, dir, name string, args ...string) error {
	cmd := exec.CommandContext(ctx, name, args...)
	cmd.Dir = dir
	cmd.Env = append(os.Environ(), "GIT_TERMINAL_PROMPT=0", "npm_config_audit=false", "npm_config_fund=false")
	output := &buildOutput{log: o.log}
	cmd.Stdout = output
	cmd.Stderr = output
	cmd.WaitDelay = 3 * time.Second
	if err := cmd.Run(); err != nil {
		if ctx.Err() != nil {
			return ctx.Err()
		}
		return fmt.Errorf("%s %s：%w %s", name, args[0], err, output.tail)
	}
	return nil
}

func copyFile(src, dst string, mode fs.FileMode) error {
	fi, err := os.Lstat(src)
	if err != nil {
		return err
	}
	if !fi.Mode().IsRegular() {
		return fmt.Errorf(tr("非普通文件：%s"), src)
	}
	f, err := os.Open(src)
	if err != nil {
		return err
	}
	defer f.Close()
	out, err := os.OpenFile(dst, os.O_CREATE|os.O_WRONLY|os.O_EXCL, mode)
	if err != nil {
		return err
	}
	_, err = io.Copy(out, f)
	closeErr := out.Close()
	if err != nil {
		return err
	}
	return closeErr
}
func copyTree(from, to string) error {
	return filepath.WalkDir(from, func(p string, d fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		rel, err := filepath.Rel(from, p)
		if err != nil {
			return err
		}
		if d.IsDir() {
			if d.Name() == "node_modules" || d.Name() == ".git" || strings.HasPrefix(d.Name(), ".cocktail-stage-") || rel == "dist" {
				return filepath.SkipDir
			}
			return os.MkdirAll(filepath.Join(to, rel), 0755)
		}
		if strings.HasPrefix(d.Name(), ".env") || d.Name() == ".npmrc" {
			return nil
		}
		return copyFile(p, filepath.Join(to, rel), 0644)
	})
}

func (o options) build(ctx context.Context, s *source, work, stage string) error {
	for _, name := range toolNames(o.sourceDir == "") {
		if _, err := exec.LookPath(name); err != nil {
			return fmt.Errorf(tr("缺少 %s，请安装编译依赖或选择预编译包"), name)
		}
	}
	root := o.sourceDir
	if root == "" {
		root = filepath.Join(work, "repo")
		o.log("[1/4] " + tr("获取官方源码") + " " + s.tag)
		if err := o.command(ctx, work, "git", "clone", "--depth", "1", "--single-branch", "--branch", s.tag, "https://github.com/"+repository+".git", root); err != nil {
			return err
		}
	} else {
		o.log("[1/4] " + tr("检查本地源码") + " " + root)
	}
	cmd := exec.CommandContext(ctx, "cargo", "metadata", "--no-deps", "--locked", "--format-version", "1")
	cmd.Dir = root
	var stderr bytes.Buffer
	cmd.Stderr = &stderr
	raw, err := cmd.Output()
	if err != nil {
		return fmt.Errorf(tr("读取 Cargo 工作区：%w %s"), err, stderr.String())
	}
	var meta struct {
		Target   string `json:"target_directory"`
		Packages []struct{ Name, Version string }
	}
	if err = json.Unmarshal(raw, &meta); err != nil {
		return err
	}
	version := ""
	for _, p := range meta.Packages {
		if p.Name == "cocktail-control" {
			version = p.Version
		}
	}
	if version == "" || meta.Target == "" {
		return errors.New(tr("未找到 Cocktail 工作区"))
	}
	if s.tag == "" {
		s.tag = version
	}
	o.log("[2/4] " + tr("编译 Rust 服务") + " " + version)
	args := []string{"build", "--locked", "--release", "-p", "cocktail-control", "-p", "cocktail-init", "--bins"}
	if err = o.command(ctx, root, "cargo", args...); err != nil {
		return err
	}
	if err = os.MkdirAll(stage, 0755); err != nil {
		return err
	}
	bin := filepath.Join(meta.Target, "release")
	if target := os.Getenv("CARGO_BUILD_TARGET"); target != "" {
		bin = filepath.Join(meta.Target, target, "release")
	}
	for _, name := range []string{"cocktail-control", "cocktail-init", "cocktail-runtime", "cocktail-agent"} {
		name += suffix()
		if err = copyFile(filepath.Join(bin, name), filepath.Join(stage, name), 0755); err != nil {
			return err
		}
	}
	o.log("[3/4] " + tr("安装管理端依赖并构建网页"))
	// Never run npm ci in the user's working tree.
	admin := filepath.Join(work, "admin")
	if err = copyTree(filepath.Join(root, "admin"), admin); err != nil {
		return err
	}
	if err = o.command(ctx, admin, npmName(), "ci"); err != nil {
		return err
	}
	if err = o.command(ctx, admin, npmName(), "run", "build"); err != nil {
		return err
	}
	if err = copyTree(filepath.Join(admin, "dist"), filepath.Join(stage, "web")); err != nil {
		return err
	}
	return nil
}
