package webhooks

import (
	"context"
	"errors"
	"fmt"
	"net"
	"net/http"
	"net/netip"
	"net/url"
	"strconv"
	"strings"
	"syscall"
	"time"
)

// ErrUnsafeURL means a webhook URL is not https or can reach a non-public address.
var ErrUnsafeURL = errors.New("webhook URL must be https and resolve only to public addresses")

// Resolver is satisfied by *net.Resolver.
type Resolver interface {
	LookupNetIP(ctx context.Context, network, host string) ([]netip.Addr, error)
}

var nonPublic = func() []netip.Prefix {
	var prefixes []netip.Prefix
	for _, prefix := range []string{
		"0.0.0.0/8", "100.64.0.0/10", "192.0.0.0/24", "192.0.2.0/24", "192.88.99.0/24", "198.18.0.0/15",
		"198.51.100.0/24", "203.0.113.0/24", "240.0.0.0/4",
		"::/96", "::ffff:0:0:0/96", "64:ff9b::/96", "64:ff9b:1::/48", "100::/64", "2001::/23",
		"2001:db8::/32", "2002::/16", "3fff::/20", "5f00::/16", "fec0::/10",
	} {
		prefixes = append(prefixes, netip.MustParsePrefix(prefix))
	}
	return prefixes
}()

// PublicAddr reports whether a is a global unicast address outside private,
// shared, loopback, link-local, site-local, documentation, benchmarking,
// reserved, IETF protocol assignment (2001::/23) and IPv4-embedding ranges of
// the IANA IPv4 and IPv6 special-purpose address registries.
func PublicAddr(a netip.Addr) bool {
	a = a.Unmap()
	if !a.IsValid() || a.Zone() != "" || !a.IsGlobalUnicast() || a.IsPrivate() {
		return false
	}
	for _, prefix := range nonPublic {
		if prefix.Contains(a) {
			return false
		}
	}
	return true
}

// CheckURL validates an endpoint URL at registration. The host must resolve,
// and every address it resolves to must be public. It returns the normalized URL.
func CheckURL(ctx context.Context, resolver Resolver, raw string) (string, error) {
	parsed, err := url.Parse(raw)
	if err != nil || len(raw) > 2048 || parsed.Scheme != "https" || parsed.Opaque != "" ||
		parsed.User != nil || parsed.Fragment != "" || parsed.Hostname() == "" {
		return "", ErrUnsafeURL
	}
	if port := parsed.Port(); port != "" {
		if n, err := strconv.Atoi(port); err != nil || n < 1 || n > 65535 {
			return "", ErrUnsafeURL
		}
	}
	host := strings.ToLower(strings.TrimSuffix(parsed.Hostname(), "."))
	if host == "localhost" || strings.HasSuffix(host, ".localhost") {
		return "", ErrUnsafeURL
	}
	if literal, err := netip.ParseAddr(host); err == nil {
		if !PublicAddr(literal) {
			return "", ErrUnsafeURL
		}
		return parsed.String(), nil
	}
	lookup, cancel := context.WithTimeout(ctx, 5*time.Second)
	defer cancel()
	addrs, err := resolver.LookupNetIP(lookup, "ip", host)
	if err != nil || len(addrs) == 0 {
		return "", fmt.Errorf("%w: the host did not resolve", ErrUnsafeURL)
	}
	for _, addr := range addrs {
		if !PublicAddr(addr) {
			return "", ErrUnsafeURL
		}
	}
	return parsed.String(), nil
}

// NewSafeClient returns the delivery client. Its dialer refuses any connection
// whose resolved address is not public, after DNS resolution and for every
// connection, so a rebinding host cannot reach an internal address. It ignores
// proxy settings and does not follow redirects.
func NewSafeClient(timeout time.Duration) *http.Client {
	dialer := &net.Dialer{
		Timeout: 5 * time.Second,
		Control: func(_, address string, _ syscall.RawConn) error {
			addrPort, err := netip.ParseAddrPort(address)
			if err != nil || !PublicAddr(addrPort.Addr()) {
				return ErrUnsafeURL
			}
			return nil
		},
	}
	return &http.Client{
		Timeout: timeout,
		Transport: &http.Transport{
			Proxy:                  nil,
			DialContext:            dialer.DialContext,
			ForceAttemptHTTP2:      true,
			TLSHandshakeTimeout:    5 * time.Second,
			ResponseHeaderTimeout:  timeout,
			MaxResponseHeaderBytes: 16 << 10,
			MaxIdleConns:           32,
			IdleConnTimeout:        90 * time.Second,
		},
		CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse },
	}
}
