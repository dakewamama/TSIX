package webhooks

import (
	"context"
	"errors"
	"net/http"
	"net/http/httptest"
	"net/netip"
	"strings"
	"testing"
	"time"
)

type stubResolver map[string][]string

func (s stubResolver) LookupNetIP(_ context.Context, _, host string) ([]netip.Addr, error) {
	values, ok := s[host]
	if !ok {
		return nil, errors.New("no such host")
	}
	var addrs []netip.Addr
	for _, value := range values {
		addrs = append(addrs, netip.MustParseAddr(value))
	}
	return addrs, nil
}

func TestPublicAddr(t *testing.T) {
	for addr, public := range map[string]bool{
		"93.184.215.14": true, "8.8.8.8": true, "2606:4700:4700::1111": true,
		"127.0.0.1": false, "10.1.2.3": false, "172.16.0.1": false, "192.168.1.1": false,
		"169.254.169.254": false, "100.64.0.1": false, "0.0.0.0": false, "255.255.255.255": false,
		"224.0.0.1": false, "198.18.0.1": false, "240.0.0.1": false, "192.0.0.8": false,
		"::1": false, "::": false, "fe80::1": false, "fc00::1": false, "fd12:3456::1": false, "ff02::1": false,
		"::ffff:127.0.0.1": false, "::ffff:10.0.0.1": false, "64:ff9b::a00:1": false, "2002:a00:1::": false,
		"2001:db8::1": false, "fe80::1%eth0": false,
		"fec0::1": false, "feff::1": false, "::7f00:1": false, "::a00:1": false, "::808:808": false,
		"::ffff:0:7f00:1": false, "192.88.99.1": false, "2001:10::1": false, "2001:20::1": false,
		"2001::1": false, "2001:2::1": false, "2001:1ff::1": false, "2001:200::1": true,
		"192.0.0.9": false, "192.0.2.1": false, "198.19.255.255": false, "198.51.100.7": false,
		"203.0.113.9": false, "240.0.0.0": false, "64:ff9b::808:808": false, "64:ff9b:1::1": false,
		"100::1": false, "2001:db8:ffff::1": false, "2002:c0a8:101::1": false, "2002:808:808::1": false,
		"3fff::1": false, "5f00::1": false, "2600::1": true, "1.1.1.1": true,
	} {
		if got := PublicAddr(netip.MustParseAddr(addr)); got != public {
			t.Errorf("PublicAddr(%s) = %t, want %t", addr, got, public)
		}
	}
}

func TestCheckURLRefusesUnsafeEndpoints(t *testing.T) {
	resolver := stubResolver{
		"hooks.example.com":     {"93.184.215.14", "2606:4700:4700::1111"},
		"internal.example.com":  {"10.0.0.7"},
		"mixed.example.com":     {"93.184.215.14", "127.0.0.1"},
		"metadata.example.com":  {"169.254.169.254"},
		"rebinding.example.com": {"::ffff:192.168.0.1"},
	}
	for _, raw := range []string{
		"http://hooks.example.com/tsix",
		"ftp://hooks.example.com/tsix",
		"https://user:pass@hooks.example.com/tsix",
		"https://hooks.example.com/tsix#fragment",
		"https:///tsix",
		"https://localhost/tsix",
		"https://api.localhost/tsix",
		"https://127.0.0.1/tsix",
		"https://[::1]/tsix",
		"https://10.0.0.1/tsix",
		"https://169.254.169.254/latest/meta-data",
		"https://[fe80::1]/tsix",
		"https://[::ffff:127.0.0.1]/tsix",
		"https://internal.example.com/tsix",
		"https://mixed.example.com/tsix",
		"https://metadata.example.com/tsix",
		"https://rebinding.example.com/tsix",
		"https://unknown.example.com/tsix",
		"https://hooks.example.com:0/tsix",
		"https://hooks.example.com/" + strings.Repeat("a", 2048),
	} {
		if _, err := CheckURL(context.Background(), resolver, raw); !errors.Is(err, ErrUnsafeURL) {
			t.Errorf("CheckURL(%.60s) = %v, want ErrUnsafeURL", raw, err)
		}
	}
	for raw, want := range map[string]string{
		"https://hooks.example.com/tsix?x=1": "https://hooks.example.com/tsix?x=1",
		"HTTPS://hooks.example.com:8443/a":   "https://hooks.example.com:8443/a",
		"https://93.184.215.14/tsix":         "https://93.184.215.14/tsix",
	} {
		got, err := CheckURL(context.Background(), resolver, raw)
		if err != nil || got != want {
			t.Errorf("CheckURL(%s) = %q, %v; want %q", raw, got, err, want)
		}
	}
}

func TestSafeClientRefusesLoopbackAfterResolution(t *testing.T) {
	var reached bool
	server := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		reached = true
		w.WriteHeader(http.StatusNoContent)
	}))
	defer server.Close()
	client := NewSafeClient(5 * time.Second)
	port := server.URL[strings.LastIndex(server.URL, ":"):]
	for _, target := range []string{server.URL, "https://localhost" + port} {
		response, err := client.Post(target, "application/json", strings.NewReader("{}"))
		if err == nil {
			response.Body.Close()
			t.Fatalf("safe client reached %s", target)
		}
		if !errors.Is(err, ErrUnsafeURL) {
			t.Fatalf("safe client error for %s = %v, want ErrUnsafeURL", target, err)
		}
	}
	if reached {
		t.Fatal("a refused request reached the server")
	}
}
