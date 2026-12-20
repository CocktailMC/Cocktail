package main

import (
	"crypto/ed25519"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"os"
	"path/filepath"
)

// Set by -ldflags at build time. Never load a key from the installation.
var signingPublicKey string

func pinnedKey() (ed25519.PublicKey, error) {
	key, err := hex.DecodeString(signingPublicKey)
	if err != nil || len(key) != ed25519.PublicKeySize {
		return nil, errors.New("missing or invalid pinned Ed25519 key")
	}
	return ed25519.PublicKey(key), nil
}

// A fixed-size trailer keeps the service host verifiable after copying or renaming.
func verifyInstaller(path string) error {
	key, err := pinnedKey()
	if err != nil {
		return err
	}
	st, err := os.Lstat(path)
	if err != nil {
		return err
	}
	if !st.Mode().IsRegular() || st.Size() <= ed25519.SignatureSize {
		return errors.New("invalid installer file")
	}
	f, err := os.Open(path)
	if err != nil {
		return err
	}
	defer f.Close()
	h := sha256.New()
	if _, err = io.CopyN(h, f, st.Size()-ed25519.SignatureSize); err != nil {
		return err
	}
	sig := make([]byte, ed25519.SignatureSize)
	if _, err = io.ReadFull(f, sig); err != nil {
		return err
	}
	message := "cocktail-installer-v1:" + hex.EncodeToString(h.Sum(nil))
	if !ed25519.Verify(key, []byte(message), sig) {
		return errors.New("installer/host signature rejected")
	}
	return nil
}

func readSignedMetadata(path string, limit int64) ([]byte, error) {
	st, err := os.Lstat(path)
	if err != nil {
		return nil, err
	}
	if !st.Mode().IsRegular() || st.Size() > limit {
		return nil, errors.New("invalid release metadata")
	}
	f, err := os.Open(path)
	if err != nil {
		return nil, err
	}
	defer f.Close()
	b, err := io.ReadAll(io.LimitReader(f, limit+1))
	if err != nil || int64(len(b)) != st.Size() {
		return nil, errors.New("incomplete release metadata")
	}
	return b, nil
}

func verifyBundle(app string) error {
	key, err := pinnedKey()
	if err != nil {
		return err
	}
	raw, err := readSignedMetadata(filepath.Join(app, "cocktail.manifest.json"), 4<<20)
	if err != nil {
		return err
	}
	sig, err := readSignedMetadata(filepath.Join(app, "cocktail.manifest.sig"), ed25519.SignatureSize)
	if err != nil {
		return err
	}
	if !ed25519.Verify(key, raw, sig) {
		return errors.New("release signature rejected")
	}
	var m struct {
		Format string
		Files  map[string]string
	}
	if err = json.Unmarshal(raw, &m); err != nil || m.Format != "cocktail-bundle-v1" {
		return errors.New("invalid signed manifest")
	}
	check := func(name string) error {
		path := filepath.Join(app, filepath.FromSlash(name))
		st, err := os.Lstat(path)
		if err != nil {
			return err
		}
		if !st.Mode().IsRegular() || m.Files[name] == "" {
			return fmt.Errorf("unsigned component: %s", name)
		}
		got, err := fileHash(path)
		if err != nil {
			return err
		}
		if got != m.Files[name] {
			return fmt.Errorf("component digest mismatch: %s", name)
		}
		delete(m.Files, name)
		return nil
	}
	for _, role := range []string{"control", "agent", "init", "runtime"} {
		if err = check("cocktail-" + role + suffix()); err != nil {
			return err
		}
	}
	if m.Files["web/index.html"] == "" {
		return errors.New("unsigned web entry point")
	}
	for _, sub := range []string{"web", "plugins"} {
		root := filepath.Join(app, sub)
		info, e := os.Lstat(root)
		if sub == "plugins" && os.IsNotExist(e) {
			continue
		}
		if e != nil || !info.IsDir() {
			return fmt.Errorf("invalid component directory: %s", sub)
		}
		err = filepath.WalkDir(root, func(path string, d fs.DirEntry, e error) error {
			if e != nil {
				return e
			}
			if d.IsDir() {
				return nil
			}
			rel, e := filepath.Rel(app, path)
			if e != nil {
				return e
			}
			return check(filepath.ToSlash(rel))
		})
		if err != nil {
			return err
		}
	}
	if len(m.Files) != 0 {
		return errors.New("missing signed component")
	}
	return nil
}
