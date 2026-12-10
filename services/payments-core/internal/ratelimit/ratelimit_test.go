package ratelimit

import (
	"testing"
	"time"
)

type clock struct{ t time.Time }

func (c *clock) now() time.Time { return c.t }

func TestBurstThenRetryAfter(t *testing.T) {
	c := &clock{time.Unix(1_700_000_000, 0)}
	l := New(Config{PerSecond: 2, Burst: 3}, c.now)
	for i := range 3 {
		if ok, _ := l.Allow("m1", "test"); !ok {
			t.Fatalf("request %d inside the burst was limited", i+1)
		}
	}
	ok, retry := l.Allow("m1", "test")
	if ok || retry != 1 {
		t.Fatalf("got allowed=%v retry=%d, want limited with retry 1", ok, retry)
	}
	c.t = c.t.Add(500 * time.Millisecond)
	if ok, _ := l.Allow("m1", "test"); !ok {
		t.Fatal("a token should have refilled after 500ms at 2 per second")
	}
}

func TestRetryAfterRoundsUpToWholeSeconds(t *testing.T) {
	c := &clock{time.Unix(1_700_000_000, 0)}
	l := New(Config{PerSecond: 0.25, Burst: 1}, c.now)
	l.Allow("m1", "test")
	if _, retry := l.Allow("m1", "test"); retry != 4 {
		t.Fatalf("retry %d, want 4", retry)
	}
	c.t = c.t.Add(1500 * time.Millisecond)
	if _, retry := l.Allow("m1", "test"); retry != 3 {
		t.Fatalf("retry %d, want 3", retry)
	}
}

func TestBucketsAreIsolatedByMerchantAndMode(t *testing.T) {
	c := &clock{time.Unix(1_700_000_000, 0)}
	l := New(Config{PerSecond: 1, Burst: 1}, c.now)
	l.Allow("m1", "test")
	if ok, _ := l.Allow("m1", "test"); ok {
		t.Fatal("second request for m1/test should be limited")
	}
	for _, id := range [][2]string{{"m2", "test"}, {"m1", "live"}} {
		if ok, _ := l.Allow(id[0], id[1]); !ok {
			t.Fatalf("%v shared a bucket with m1/test", id)
		}
	}
}

func TestIdleBucketsAreSwept(t *testing.T) {
	c := &clock{time.Unix(1_700_000_000, 0)}
	l := New(Config{PerSecond: 1, Burst: 1}, c.now)
	l.Allow("m1", "test")
	c.t = c.t.Add(idleAfter)
	l.Allow("m2", "test")
	if len(l.buckets) != 1 {
		t.Fatalf("%d buckets, want 1", len(l.buckets))
	}
}
