package main

import (
	"archive/tar"
	"archive/zip"
	"bytes"
	"compress/gzip"
	"context"
	"crypto/ed25519"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func must(t *testing.T, err error) {
	t.Helper()
	if err != nil {
		t.Fatal(err)
	}
}

func bundle(t *testing.T) source {
	t.Helper()
	var buf bytes.Buffer
	pub, key, err := ed25519.GenerateKey(nil)
	must(t, err)
	prev := signingPublicKey
	t.Cleanup(func() { signingPublicKey = prev })
	signingPublicKey = hex.EncodeToString(pub)
	host := filepath.Join(t.TempDir(), "host")
	payload := []byte("test host")
	h := sha256.Sum256(payload)
	signature := ed25519.Sign(key, []byte("cocktail-installer-v1:"+hex.EncodeToString(h[:])))
	must(t, os.WriteFile(host, append(payload, signature...), 0700))
	original := installerPath
	installerPath = func() (string, error) { return host, nil }
	t.Cleanup(func() { installerPath = original })
	files := map[string][]byte{"web/index.html": []byte("html")}
	for _, role := range []string{"control", "agent", "init", "runtime"} {
		files["cocktail-"+role+suffix()] = []byte(role)
	}
	hashes := map[string]string{}
	for n, data := range files {
		h := sha256.Sum256(data)
		hashes[n] = hex.EncodeToString(h[:])
	}
	raw, err := json.Marshal(map[string]any{"format": "cocktail-bundle-v1", "files": hashes})
	must(t, err)
	files["cocktail.manifest.json"] = raw
	files["cocktail.manifest.sig"] = ed25519.Sign(key, raw)
	if platform == "windows" {
		z := zip.NewWriter(&buf)
		for n, data := range files {
			f, err := z.Create(n)
			must(t, err)
			_, err = f.Write(data)
			must(t, err)
		}
		must(t, z.Close())
	} else {
		g := gzip.NewWriter(&buf)
		a := tar.NewWriter(g)
		for n, data := range files {
			prefix := "./usr/bin/"
			if strings.HasPrefix(n, "web/") {
				prefix = "./usr/share/cocktail/"
			}
			must(t, a.WriteHeader(&tar.Header{Name: prefix + n, Size: int64(len(data)), Mode: 0644}))
			_, err := a.Write(data)
			must(t, err)
		}
		must(t, a.Close())
		must(t, g.Close())
	}
	p := filepath.Join(t.TempDir(), "package")
	must(t, os.WriteFile(p, buf.Bytes(), 0600))
	hash := sha256.Sum256(buf.Bytes())
	return source{name: "local", location: p, hash: hex.EncodeToString(hash[:])}
}

func TestSignatureRequired(t *testing.T) {
	s := bundle(t)
	for _, file := range []string{"cocktail-agent" + suffix(), "web/index.html", "web/extra.js", "cocktail.manifest.json", "cocktail.manifest.sig"} {
		dir := t.TempDir()
		must(t, unpack(s.location, dir, platform))
		must(t, validateApp(dir))
		must(t, os.WriteFile(filepath.Join(dir, file), []byte("changed"), 0600))
		if validateApp(dir) == nil {
			t.Errorf("accepted changed %s", file)
		}
	}
}

func TestInstallAndUpgrade(t *testing.T) {
	t.Setenv("COCKTAIL_DATA_DIR", "")
	s := bundle(t)
	o := options{dir: filepath.Join(t.TempDir(), "安装 路径")}
	ctx := context.Background()
	must(t, install(ctx, o, s))
	if err := install(ctx, o, s); err == nil {
		t.Fatal("implicit upgrade")
	}
	data := filepath.Join(o.dir, "data")
	must(t, os.Mkdir(data, 0700))
	keep := filepath.Join(data, "keep")
	must(t, os.WriteFile(keep, []byte("sentinel"), 0600))
	o.upgrade = true
	bad := s
	bad.hash = strings.Repeat("0", 64)
	if err := install(ctx, o, bad); err == nil {
		t.Fatal("accepted bad hash")
	}
	app := filepath.Join(o.dir, "app")
	_, err := os.Stat(filepath.Join(app, marker))
	must(t, err)
	must(t, install(ctx, o, s))
	got, err := os.ReadFile(keep)
	must(t, err)
	if string(got) != "sentinel" {
		t.Fatal("data modified")
	}
	copies, err := filepath.Glob(filepath.Join(o.dir, "app-backup-*"))
	must(t, err)
	if len(copies) != 1 {
		t.Fatal(copies)
	}
	must(t, os.Mkdir(filepath.Join(app, "data"), 0700))
	if _, err = check(o); err == nil {
		t.Fatal("app/data not protected")
	}
}

func TestRefuseUnmanagedAndLocked(t *testing.T) {
	t.Setenv("COCKTAIL_DATA_DIR", "")
	o := options{dir: t.TempDir(), upgrade: true}
	must(t, os.Mkdir(filepath.Join(o.dir, ".cocktail-install.lock"), 0700))
	if err := install(context.Background(), o, bundle(t)); err == nil {
		t.Fatal("ignored lock")
	}
	must(t, os.Mkdir(filepath.Join(o.dir, "app"), 0700))
	if _, err := check(o); err == nil {
		t.Fatal("accepted unmanaged directory")
	}
}

func TestRejectUnsafeMembers(t *testing.T) {
	u := unpacker{t.TempDir(), "linux", 1024, 0}
	for _, n := range []string{"../x", "web/../bad", "web/../../x", "/root", "C:/foo", "web/a:b", "web/.. /x", "web/..\\x"} {
		if err := u.member(n, 0644, 0, strings.NewReader("")); err == nil {
			t.Error(n)
		}
	}
	if err := u.member("web/a", os.ModeSymlink, 0, nil); err == nil {
		t.Fatal("accepted symlink")
	}
	if err := u.member("web/a", 0644, 1<<20, nil); err == nil {
		t.Fatal("size limit")
	}
	must(t, u.member("web/a", 0644, 1, strings.NewReader("x")))
	if err := u.member("web/a", 0644, 1, strings.NewReader("y")); err == nil {
		t.Fatal("duplicate")
	}
}

func TestReleaseSelection(t *testing.T) {
	arm := []asset{{Name: "Cocktail.x.Linux.aarch64.tar.gz"}}
	list := []release{
		{Tag: "stable", Published: time.Unix(10, 0), Assets: arm},
		{Tag: "x86", Published: time.Unix(40, 0), Assets: []asset{{Name: "Cocktail.x.Linux.x86_64.tar.gz"}}},
		{Tag: "AT", Prerelease: true, Published: time.Unix(20, 0), Assets: arm},
		{Tag: "draft", Draft: true, Published: time.Unix(30, 0), Assets: arm},
		{Tag: "other", Published: time.Unix(50, 0), Assets: []asset{{Name: "Cocktail.install.Linux.aarch64"}, {Name: "Cocktail.x.Windows.aarch64.zip"}}},
	}
	items, err := compatibleReleases(list, false, "linux", "aarch64")
	must(t, err)
	if len(items) != 2 || items[0].Tag != "AT" || items[1].Tag != "stable" {
		t.Fatal(items)
	}
	items, err = compatibleReleases(list, true, "linux", "aarch64")
	must(t, err)
	if len(items) != 1 || items[0].Tag != "stable" {
		t.Fatal(items)
	}
	if _, err := compatibleReleases(list[1:], true, "linux", "aarch64"); err == nil {
		t.Fatal("no compatible stable package")
	}
	items, err = compatibleReleases(list, false, "linux", "x86_64")
	must(t, err)
	if len(items) != 1 || items[0].Tag != "x86" {
		t.Fatal(items)
	}
	r := items[0]
	r.Assets = []asset{{Name: "Cocktail.x.Linux.x86_64.tar.gz"}, {Name: "Cocktail.x.Windows.x86_64.zip"}, {Name: "SHA256SUMS"}}
	for _, sys := range []string{"windows", "linux"} {
		_, s, err := r.match(sys, "x86_64")
		must(t, err)
		if s.Name != "SHA256SUMS" {
			t.Fatal(s)
		}
		if _, _, err = r.match(sys, "aarch64"); err == nil {
			t.Fatal("wrong architecture")
		}
	}
}

func TestMixedArchitectureReleases(t *testing.T) {
	r := release{Assets: []asset{
		{Name: "Cocktail.v1.Windows.aarch64.zip"}, {Name: "Cocktail.v1.Linux.aarch64.tar.gz"},
		{Name: "Cocktail.v1.Windows.x86_64.zip"}, {Name: "Cocktail.v1.Linux.x86_64.tar.gz"},
		{Name: "Cocktail.install.Windows.aarch64.exe"}, {Name: "SHA256SUMS"},
	}}
	for _, os := range []string{"windows", "linux"} {
		for _, arch := range []string{"x86_64", "aarch64"} {
			pkg, _, err := r.match(os, arch)
			must(t, err)
			if !strings.Contains(strings.ToLower(pkg.Name), "."+os+"."+arch+".") {
				t.Fatal(pkg.Name)
			}
		}
	}
}

func TestChecksums(t *testing.T) {
	line := strings.Repeat("a", 64) + "  archive\n"
	_, err := checksum(line, "archive")
	must(t, err)
	for _, s := range []string{line + line, "bad  archive", ""} {
		if _, err = checksum(s, "archive"); err == nil {
			t.Fatal("invalid manifest")
		}
	}
	if _, err = resolve(context.Background(), options{archive: "local"}); err == nil {
		t.Fatal("missing hash")
	}
}
