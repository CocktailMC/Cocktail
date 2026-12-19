package main

import (
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"testing"

	tea "charm.land/bubbletea/v2"
	"github.com/charmbracelet/x/ansi"
)

func TestAllTranslations(t *testing.T) {
	keys := regexp.MustCompile(`tr\("([^"]+)"\)`)
	formats := regexp.MustCompile(`%[.0-9]*[a-z]`)
	paths, err := filepath.Glob("*.go")
	must(t, err)
	used := map[string]bool{}
	for _, p := range paths {
		if strings.HasSuffix(p, "_test.go") {
			continue
		}
		s, err := os.ReadFile(p)
		must(t, err)
		for _, m := range keys.FindAllStringSubmatch(string(s), -1) {
			used[m[1]] = true
			if _, ok := messages[m[1]]; !ok {
				t.Errorf("%s: missing %q", p, m[1])
			}
		}
	}
	for key, vals := range messages {
		if !used[key] {
			t.Errorf("unused key: %s", key)
		}
		if len(vals) != len(codes)-1 {
			t.Fatalf("incomplete: %s", key)
		}
		for i, v := range vals {
			if strings.TrimSpace(v) == "" || !slices.Equal(formats.FindAllString(key, -1), formats.FindAllString(v, -1)) {
				t.Errorf("%s %q: %q", codes[i+1], key, v)
			}
		}
	}
}
func TestLanguageSelection(t *testing.T) {
	old := language
	defer func() { language = old }()
	for v, want := range map[string]int{"zh_Hans_CN": 0, "zh_Hant_HK": 1, "zh_TW.UTF-8": 1, "en-GB": 2, "ru_RU": 3, "de_DE.UTF-8": 4, "ja_JP": 5, "es-MX": 6, "ko_KR": 7, "fr_CA": 8, "invalid": -1} {
		if got := localeIndex(v); got != want {
			t.Errorf("%s: %d", v, got)
		}
	}
	t.Setenv("COCKTAIL_INSTALL_LANG", "es")
	t.Setenv("LC_ALL", "zh_TW")
	if detectLanguage() != 6 {
		t.Fatal("env")
	}
	t.Setenv("COCKTAIL_INSTALL_LANG", "")
	if detectLanguage() != 1 {
		t.Fatal("LC_ALL")
	}
	if platform == "windows" {
		for _, key := range []string{"LC_ALL", "LC_MESSAGES", "LANG"} {
			t.Setenv(key, "C.UTF-8")
		}
		if want := localeIndex(systemLocale()); want >= 0 && detectLanguage() != want {
			t.Fatal("C locale masked Windows locale")
		}
	}
	for i, code := range codes {
		o, e := parse([]string{"--lang", code})
		must(t, e)
		if !o.tui || language != i {
			t.Fatal(code)
		}
		o, e = parse([]string{"--lang=" + code, "status"})
		must(t, e)
		if o.action != "status" || language != i {
			t.Fatal(code)
		}
		o, e = parse([]string{"install", "--dry-run", "--lang", code})
		must(t, e)
		if o.tui || !o.dry || language != i {
			t.Fatal(code)
		}
	}
	if _, e := parse([]string{"--lang", "xx"}); e == nil {
		t.Fatal("invalid locale")
	}
}
func TestLanguageMenu(t *testing.T) {
	old := language
	defer func() { language = old }()
	dir := t.TempDir()
	m := newUI(options{dir: dir})
	for i, code := range codes {
		m.Update(tea.KeyPressMsg{Code: 'l', Text: "l"})
		if m.page != "language" || len(m.rows) != len(codes) {
			t.Fatal(m.page)
		}
		m.Update(tea.KeyPressMsg{Code: '1' + rune(i), Text: string('1' + rune(i))})
		m.Update(tea.KeyPressMsg{Code: tea.KeyEnter})
		if m.page != "home" || m.opts.dir != dir || language != i || m.rows[0].title != tr("安装 Cocktail") {
			t.Fatal(code, m.page, language)
		}
		m.opts.action = "uninstall"
		m.opts.upgrade = true
		m.width = 48
		for _, page := range []string{"home", "method", "channel", "confirm", "doctor", "info"} {
			m.open(page)
			if page == "confirm" && m.rows[m.pos].key != "back" {
				t.Fatal(code)
			}
			for _, line := range strings.Split(m.View().Content, "\n") {
				if ansi.StringWidth(line) > m.width {
					t.Fatalf("%s %s too wide: %q", code, page, line)
				}
			}
		}
		m.home()
	}
}
