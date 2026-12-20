package main

import (
	"context"
	"crypto/sha256"
	"fmt"
	"io"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

type proxyTransport func(*http.Request) (*http.Response, error)

func (fn proxyTransport) RoundTrip(r *http.Request) (*http.Response, error) { return fn(r) }

const assetURL = "https://github.com/CocktailMC/Cocktail/releases/download/v1/Cocktail.1%2BB12.Windows.aarch64.zip"

func TestProxyScope(t *testing.T) {
	t.Setenv("COCKTAIL_GH_PROXY", "1")
	if !proxyAsset(assetURL) {
		t.Fatal("missing release proxy")
	}
	for _, u := range []string{"https://api.github.com/repos/CocktailMC/Cocktail/releases",
		"https://github.com/other/project/releases/download/v1/app.zip", assetURL + "?x=1", githubProxy + assetURL, githubProxyV4 + assetURL} {
		if proxyAsset(u) {
			t.Fatal(u)
		}
	}
	t.Setenv("COCKTAIL_GH_PROXY", "0")
	if proxyAsset(assetURL) {
		t.Fatal("direct mode")
	}
}

type brokenBody struct{ io.Reader }

func (b brokenBody) Read(p []byte) (int, error) {
	n, err := b.Reader.Read(p)
	if err == io.EOF {
		err = io.ErrUnexpectedEOF
	}
	return n, err
}

func TestProxyFetch(t *testing.T) {
	t.Setenv("COCKTAIL_GH_PROXY", "1")
	prev := http.DefaultTransport
	t.Cleanup(func() { http.DefaultTransport = prev })
	for _, mode := range []string{"ok", "interrupted", "direct", "corrupt", "cancel"} {
		t.Run(mode, func(t *testing.T) {
			ctx, cancel := context.WithCancel(context.Background())
			defer cancel()
			calls := 0
			http.DefaultTransport = proxyTransport(func(r *http.Request) (*http.Response, error) {
				calls++
				var body io.Reader = strings.NewReader("verified")
				if calls == 1 {
					if r.URL.String() != "https://v4.gh-proxy.org/"+assetURL || r.Host != "v4.gh-proxy.org" {
						t.Fatal(r.URL)
					}
					switch mode {
					case "interrupted", "direct":
						body = brokenBody{strings.NewReader("long partial download")}
					case "corrupt":
						body = strings.NewReader("different")
					case "cancel":
						cancel()
						return nil, context.Canceled
					}
				} else if calls == 2 {
					if r.Host != "gh-proxy.com" || r.URL.String() != githubProxy+assetURL || (mode != "interrupted" && mode != "direct") {
						t.Fatal(r.URL)
					}
					if mode == "direct" {
						return &http.Response{StatusCode: 404, Body: io.NopCloser(body), Header: make(http.Header)}, nil
					}
				} else if calls != 3 || mode != "direct" || r.URL.String() != assetURL {
					t.Fatal(r.URL)
				}
				return &http.Response{StatusCode: 200, Body: io.NopCloser(body), Header: make(http.Header)}, nil
			})
			s := source{location: assetURL, online: true, hash: fmt.Sprintf("%x", sha256.Sum256([]byte("verified")))}
			dest := filepath.Join(t.TempDir(), "download")
			err := s.fetch(ctx, dest, func(string) {})
			if mode == "corrupt" || mode == "cancel" {
				if err == nil || calls != 1 {
					t.Fatal(err, calls)
				}
				return
			}
			must(t, err)
			data, err := os.ReadFile(dest)
			must(t, err)
			if string(data) != "verified" {
				t.Fatal(string(data))
			}
		})
	}
}
