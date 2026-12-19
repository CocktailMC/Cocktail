package main

import (
	_ "embed"
	"encoding/json"
	"fmt"
	"os"
	"strings"
)

// Each row starts with Traditional Chinese. The Simplified Chinese key is
// the original text. Keep codes and names in the same order as the catalog.
var codes = [...]string{"zh-CN", "zh-TW", "en", "ru", "de", "ja", "es", "ko", "fr"}
var names = [...]string{"简体中文", "繁體中文", "English", "Русский", "Deutsch", "日本語", "Español", "한국어", "Français"}

//go:embed translations.json
var catalogJSON []byte
var messages map[string][]string

// Only changed before running a command or from the idle home menu.
var language int

func init() {
	if err := json.Unmarshal(catalogJSON, &messages); err != nil {
		panic(err)
	}
}
func tr(key string) string {
	if language == 0 {
		return key
	}
	if values := messages[key]; len(values) == len(codes)-1 {
		return values[language-1]
	}
	return key
}
func localeIndex(raw string) int {
	base, _, _ := strings.Cut(strings.ToLower(strings.TrimSpace(raw)), ".")
	base, _, _ = strings.Cut(base, "@")
	parts := strings.Split(strings.ReplaceAll(base, "_", "-"), "-")
	if parts[0] == "zh" {
		for _, p := range parts[1:] {
			switch p {
			case "hant", "tw", "hk", "mo":
				return 1
			case "hans", "cn", "sg":
				return 0
			}
		}
		return 0
	}
	for i, code := range codes {
		if code == parts[0] {
			return i
		}
	}
	return -1
}

func detectLanguage() int {
	for _, k := range []string{"COCKTAIL_INSTALL_LANG", "LC_ALL", "LC_MESSAGES", "LANG"} {
		if v := os.Getenv(k); v != "" && v != "auto" {
			// Windows terminals may set C.UTF-8 for encoding alone.
			base, _, _ := strings.Cut(strings.ToUpper(v), ".")
			if platform == "windows" && (base == "C" || base == "POSIX") {
				continue
			}
			if id := localeIndex(v); id >= 0 {
				return id
			}
			return 2
		}
	}
	if id := localeIndex(systemLocale()); id >= 0 {
		return id
	}
	return 2
}

// Read the language before flag.Parse so even --help is localized.
func parseLanguage(args []string) ([]string, error) {
	language = detectLanguage()
	rest := make([]string, 0, len(args))
	for i := 0; i < len(args); i++ {
		a := args[i]
		if a == "--" {
			rest = append(rest, args[i:]...)
			break
		}
		key, value, hasValue := strings.Cut(a, "=")
		switch key {
		case "--lang", "-lang":
			if !hasValue && i+1 < len(args) {
				i++
				value = args[i]
			}
			if value == "auto" {
				language = detectLanguage()
				continue
			}
			id := localeIndex(value)
			if id < 0 {
				return nil, fmt.Errorf("%s %q (%s)", tr("不支持的语言"), value, strings.Join(codes[:], ", "))
			}
			language = id
		default:
			rest = append(rest, a)
			switch strings.TrimLeft(key, "-") {
			case "bind", "install-dir", "source-dir", "mode", "backup", "archive", "version", "sha256":
				if !hasValue && i+1 < len(args) {
					i++
					rest = append(rest, args[i])
				}
			}
		}
	}
	return rest, nil
}

// Localize source labels on display, never the path or stored metadata.
func displayOrigin(name string) string {
	for _, entry := range []struct{ prefix, label string }{
		{"local: ", tr("本地源码")}, {"GitHub: ", tr("GitHub 源码")},
		{"本地源码 ", tr("本地源码")}, {"GitHub 源码 ", tr("GitHub 源码")},
	} {
		if path, ok := strings.CutPrefix(name, entry.prefix); ok {
			return entry.label + " " + path
		}
	}
	return name
}
