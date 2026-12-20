package main

import (
	"context"
	"fmt"
	"io"
	"net/http"
	"strings"
	"testing"
	"testing/synctest"
	"time"
)

type waitingBody struct{ ctx context.Context }

func (b waitingBody) Read([]byte) (int, error) {
	<-b.ctx.Done()
	return 0, b.ctx.Err()
}

func TestDownloadIdleFallback(t *testing.T) {
	t.Setenv("COCKTAIL_GH_PROXY", "1")
	synctest.Test(t, func(t *testing.T) {
		original := http.DefaultTransport
		defer func() { http.DefaultTransport = original }()
		var calls int
		var lines []string
		var data strings.Builder
		http.DefaultTransport = proxyTransport(func(r *http.Request) (*http.Response, error) {
			calls++
			var body io.Reader
			switch calls {
			case 1:
				<-r.Context().Done() // No headers at all.
				return nil, r.Context().Err()
			case 2:
				body = io.MultiReader(strings.NewReader("partial"), waitingBody{r.Context()})
			case 3:
				body = strings.NewReader("done")
			default:
				t.Fatal("too many attempts")
			}
			return &http.Response{StatusCode: 200, ContentLength: -1, Body: io.NopCloser(body)}, nil
		})
		start := time.Now()
		err := download(context.Background(), assetURL, &data, 100, func() error {
			data.Reset()
			return nil
		}, func(s string) { lines = append(lines, s) })
		if err != nil || time.Since(start) != 2*downloadIdle || data.String() != "done" {
			t.Fatalf("elapsed %s, body %q, error %v", time.Since(start), data.String(), err)
		}
		output := strings.Join(lines, "\n")
		for _, want := range []string{"↓ gh-proxy.com", "↓ github.com", "v4.gh-proxy.org", "30"} {
			if !strings.Contains(output, want) {
				t.Fatal(output)
			}
		}
	})
}

type slowReader struct{ chunks int }

func (s *slowReader) Read(p []byte) (int, error) {
	if s.chunks == 0 {
		return 0, io.EOF
	}
	time.Sleep(downloadIdle / 2)
	s.chunks--
	return copy(p, strings.Repeat("a", 1024)), nil
}

func TestSmallChunksKeepDownloadAlive(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		original := http.DefaultTransport
		defer func() { http.DefaultTransport = original }()
		http.DefaultTransport = proxyTransport(func(r *http.Request) (*http.Response, error) {
			return &http.Response{StatusCode: 200, ContentLength: 4096, Body: io.NopCloser(&slowReader{4})}, nil
		})
		var lines []string
		err := download(context.Background(), assetURL, io.Discard, 4096, nil, func(s string) {
			if strings.HasPrefix(s, "↓ ") {
				lines = append(lines, s)
			}
		})
		if err != nil || len(lines) != 4 {
			t.Fatalf("%v %v", err, lines)
		}
		for i, line := range lines {
			if !strings.Contains(line, fmt.Sprintf("%d.0%%", 25*(i+1))) || !strings.Contains(line, "KiB/s") {
				t.Fatal(line)
			}
		}
	})
}
