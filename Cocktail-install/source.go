package main

import (
	"fmt"
	"io"
	"io/fs"
	"os"
	"os/exec"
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
