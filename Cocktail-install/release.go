package main

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"time"
)

const repository = "CocktailMC/Cocktail"
const maxPackage = 1 << 30

type asset struct {
	Name   string
	URL    string `json:"browser_download_url"`
	Digest string
}
type release struct {
	Tag               string    `json:"tag_name"`
	Published         time.Time `json:"published_at"`
	Draft, Prerelease bool
	Assets            []asset
}
type source struct {
	tag, name, location, hash string
	online                    bool
}

const githubProxyV4 = "https://v4.gh-proxy.org/"
const githubProxy = "https://gh-proxy.com/"
const githubAssets = "https://github.com/" + repository + "/releases/download/"

// Only relay public Cocktail assets. API requests and URLs carrying parameters
// stay on the original route. A nil reset means this download must be direct.
func proxyAsset(address string) bool {
	return os.Getenv("COCKTAIL_GH_PROXY") != "0" &&
		strings.HasPrefix(address, githubAssets) &&
		!strings.ContainsAny(address, "?#")
}

func download(ctx context.Context, address string, dest io.Writer, limit int64, reset func() error, log func(string)) error {
	if reset != nil && proxyAsset(address) {
		for _, route := range []string{githubProxyV4, githubProxy} {
			out := &meter{dest: dest, log: log}
			err := downloadOnce(ctx, address, out, limit, route)
			if err == nil || ctx.Err() != nil || out.writeFailed {
				return err
			}
			if log != nil {
				log(tr("线路失败，正在切换") + "  " + err.Error())
			}
			if err := reset(); err != nil {
				return err
			}
		}
	}
	return downloadOnce(ctx, address, &meter{dest: dest, log: log}, limit, "")
}

const downloadIdle = 30 * time.Second

func downloadOnce(ctx context.Context, address string, out *meter, limit int64, route string) error {
	attempt, cancel := context.WithCancelCause(ctx)
	defer cancel(nil)
	req, err := http.NewRequestWithContext(attempt, "GET", address, nil)
	if err != nil {
		return err
	}
	if req.URL.User != nil || req.URL.Scheme != "https" || (req.URL.Host != "api.github.com" && req.URL.Host != "github.com") {
		return errors.New(tr("非官方发布地址"))
	}
	if route != "" {
		req.URL, err = url.Parse(route + address)
		if err != nil {
			return err
		}
		req.Host = req.URL.Host
	}
	req.Header.Set("User-Agent", "Cocktail-install/1")
	client := http.Client{Timeout: 15 * time.Minute, CheckRedirect: func(r *http.Request, via []*http.Request) error {
		if r.URL.Scheme != "https" || len(via) > 6 {
			return errors.New(tr("下载重定向无效"))
		}
		return nil
	}}
	if out.log != nil {
		out.log(tr("正在连接") + "  " + req.URL.Host)
	}
	// Bound both the wait for headers and any gap between chunks. Cancelling
	// this attempt must leave the parent context usable for the next route.
	stalled := fmt.Errorf(tr("%s 连续 %d 秒未收到数据"), req.URL.Host, int(downloadIdle/time.Second))
	timer := time.AfterFunc(downloadIdle, func() { cancel(stalled) })
	defer timer.Stop()
	resp, err := client.Do(req)
	if err != nil {
		if cause := context.Cause(attempt); cause != nil {
			return cause
		}
		return err
	}
	defer resp.Body.Close()
	if resp.StatusCode != 200 {
		return fmt.Errorf(tr("GitHub %s (%s)，可改用 --archive 和 --sha256"), resp.Status, address)
	}
	timer.Reset(downloadIdle)
	out.timer, out.host = timer, req.URL.Host
	out.size, out.started = resp.ContentLength, time.Now()
	n, err := io.Copy(out, io.LimitReader(resp.Body, limit+1))
	timer.Stop()
	if cause := context.Cause(attempt); cause != nil {
		return cause
	}
	if n > limit {
		return errors.New(tr("下载超出大小限制"))
	}
	if err == nil && n > 0 && out.reported != n {
		out.report(time.Now())
	}
	return err
}

func (a asset) matches(platform, arch string) bool {
	suffix := ".linux." + arch + ".tar.gz"
	if platform == "windows" {
		suffix = ".windows." + arch + ".zip"
	}
	return strings.HasPrefix(a.Name, "Cocktail.") && strings.HasSuffix(strings.ToLower(a.Name), suffix)
}

func (r release) match(platform, arch string) (asset, asset, error) {
	var pkg, sums asset
	for _, a := range r.Assets {
		if a.Name == "SHA256SUMS" {
			sums = a
		}
		if a.matches(platform, arch) {
			if pkg.Name != "" {
				return pkg, sums, errors.New(tr("存在多个匹配的安装包"))
			}
			pkg = a
		}
	}
	if pkg.Name == "" {
		return pkg, sums, fmt.Errorf(tr("%s 缺少 %s/%s 的发布包"), r.Tag, platform, arch)
	}
	return pkg, sums, nil
}

func checksum(body, name string) (string, error) {
	var hash string
	for _, line := range strings.Split(body, "\n") {
		fields := strings.Fields(line)
		if len(fields) == 2 && strings.TrimPrefix(fields[1], "*") == name {
			if hash != "" {
				return "", errors.New(tr("校验清单有重复项"))
			}
			hash = fields[0]
		}
	}
	if !validHash(hash) {
		return "", fmt.Errorf(tr("未找到有效的 SHA-256 校验值：%s"), name)
	}
	return strings.ToLower(hash), nil
}
func validHash(s string) bool { _, err := hex.DecodeString(s); return err == nil && len(s) == 64 }

func resolve(ctx context.Context, o options) (source, error) {
	if o.archive != "" {
		if !validHash(o.hash) {
			return source{}, errors.New(tr("校验值须为 64 位十六进制字符"))
		}
		fi, err := os.Stat(o.archive)
		if err != nil {
			return source{}, err
		}
		if !fi.Mode().IsRegular() || fi.Size() > maxPackage {
			return source{}, errors.New(tr("本地安装包超过 1 GiB 或不是普通文件"))
		}
		return source{"", filepath.Base(o.archive), o.archive, strings.ToLower(o.hash), false}, nil
	}
	var buf strings.Builder
	var r release
	if o.version != "" {
		address := "https://api.github.com/repos/" + repository + "/releases/tags/" + url.PathEscape(o.version)
		if err := download(ctx, address, &buf, 16<<20, nil, nil); err != nil {
			return source{}, err
		}
		if err := json.Unmarshal([]byte(buf.String()), &r); err != nil {
			return source{}, err
		}
		if r.Draft || r.Tag != o.version {
			return source{}, errors.New(tr("没有符合条件的已发布版本"))
		}
	} else {
		list, err := catalog(ctx, o.stable)
		if err != nil {
			return source{}, err
		}
		r = list[0]
	}
	pkg, sums, err := r.match(platform, arch)
	if err != nil {
		return source{}, err
	}
	digest, _ := strings.CutPrefix(pkg.Digest, "sha256:")
	if sums.Name != "" {
		buf.Reset()
		var reset func() error
		if validHash(digest) {
			reset = func() error { buf.Reset(); return nil }
		}
		if err = download(ctx, sums.URL, &buf, 1<<20, reset, nil); err != nil {
			return source{}, err
		}
		h, err := checksum(buf.String(), pkg.Name)
		if err != nil {
			return source{}, err
		}
		if digest != "" && !strings.EqualFold(digest, h) {
			return source{}, errors.New(tr("发布摘要与 SHA256SUMS 不一致"))
		}
		digest = h
	}
	if !validHash(digest) {
		return source{}, errors.New(tr("发布包缺少 SHA-256"))
	}
	return source{r.Tag, pkg.Name, pkg.URL, strings.ToLower(digest), true}, nil
}

type meter struct {
	dest                  io.Writer
	writeFailed           bool
	timer                 *time.Timer
	host                  string
	total, size, reported int64
	started, last         time.Time
	log                   func(string)
}

func (m *meter) Write(p []byte) (int, error) {
	if len(p) == 0 {
		return 0, nil
	}
	// Only time the wait for network data. A slow disk or terminal can
	// block here, and switching mirrors cannot fix a local write failure.
	m.timer.Stop()
	n, err := m.dest.Write(p)
	if err == nil && n != len(p) {
		err = io.ErrShortWrite
	}
	if err != nil {
		m.writeFailed = true
		return n, err
	}
	m.total += int64(n)
	if m.log != nil && time.Since(m.last) >= time.Second {
		m.report(time.Now())
	}
	m.timer.Reset(downloadIdle)
	return n, nil
}

func (m *meter) report(now time.Time) {
	if m.log == nil {
		return
	}
	line := fmt.Sprintf("↓ %s  %.1f KiB", m.host, float64(m.total)/1024)
	if m.size > 0 {
		line += fmt.Sprintf(" / %.1f MiB (%.1f%%)", float64(m.size)/(1<<20), 100*float64(m.total)/float64(m.size))
	}
	from := m.last
	if from.IsZero() {
		from = m.started
	}
	if elapsed := now.Sub(from); elapsed >= 100*time.Millisecond {
		line += fmt.Sprintf("  %.1f KiB/s", float64(m.total-m.reported)/1024/elapsed.Seconds())
	}
	m.last, m.reported = now, m.total
	m.log(line)
}

// Copy both local and remote inputs into private staging so extraction uses the verified bytes.
func (s source) fetch(ctx context.Context, dest string, log func(string)) error {
	f, err := os.OpenFile(dest, os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0600)
	if err != nil {
		return err
	}
	h := sha256.New()
	w := io.MultiWriter(f, h)
	if s.online {
		err = download(ctx, s.location, w, maxPackage, func() error {
			h.Reset()
			if err := f.Truncate(0); err != nil {
				return err
			}
			_, err := f.Seek(0, io.SeekStart)
			return err
		}, log)
	} else {
		var input *os.File
		input, err = os.Open(s.location)
		if err == nil {
			var n int64
			n, err = io.Copy(w, io.LimitReader(input, maxPackage+1))
			input.Close()
			if n > maxPackage {
				err = errors.New(tr("本地安装包超过 1 GiB 或不是普通文件"))
			}
		}
	}
	closeErr := f.Close()
	if err != nil {
		return err
	}
	if closeErr != nil {
		return closeErr
	}
	if hex.EncodeToString(h.Sum(nil)) != s.hash {
		return errors.New(tr("SHA-256 不匹配，已中止安装"))
	}
	return nil
}

func catalog(ctx context.Context, stable bool) ([]release, error) {
	var buf strings.Builder
	if err := download(ctx, "https://api.github.com/repos/"+repository+"/releases?per_page=100", &buf, 16<<20, nil, nil); err != nil {
		return nil, err
	}
	var list []release
	if err := json.Unmarshal([]byte(buf.String()), &list); err != nil {
		return nil, err
	}
	return compatibleReleases(list, stable, platform, arch)
}

func compatibleReleases(list []release, stable bool, platform, arch string) ([]release, error) {
	items := make([]release, 0, len(list))
	for _, r := range list {
		if r.Draft || r.Published.IsZero() || (stable && r.Prerelease) {
			continue
		}
		// Skip only absent platforms. Duplicate assets must still fail in match.
		for _, a := range r.Assets {
			if a.matches(platform, arch) {
				items = append(items, r)
				break
			}
		}
	}
	if len(items) == 0 {
		return nil, fmt.Errorf("%s (%s/%s)", tr("没有符合条件的已发布版本"), platform, arch)
	}
	sort.SliceStable(items, func(i, j int) bool { return items[i].Published.After(items[j].Published) })
	return items, nil
}
func (r release) describe() string {
	kind := tr("正式版")
	if r.Prerelease {
		kind = tr("预发布")
	}
	available := platform + "/" + arch
	if _, _, err := r.match(platform, arch); err != nil {
		available = err.Error()
	}
	return fmt.Sprintf("%-22s  %s  %s  %s", r.Tag, r.Published.Format("2006-01-02"), kind, available)
}
