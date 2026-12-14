package ratelimit

import (
	"fmt"
	"testing"
	"time"
)

func TestSweepDoesNotRefillASlowBucket(t *testing.T) {
	c := &clock{time.Unix(1_700_000_000, 0)}
	l := New(Config{PerSecond: 0.001, Burst: 1}, c.now)
	if ok, _ := l.Allow("m1", "test"); !ok {
		t.Fatal("first request limited")
	}
	c.t = c.t.Add(idleAfter)
	if ok, retry := l.Allow("m1", "test"); ok {
		t.Fatalf("allowed after %v with a 1000s refill; sweep handed out a fresh bucket (retry %d)", idleAfter, retry)
	}
}

func TestRetryAfterIsAlwaysPositive(t *testing.T) {
	for _, perSecond := range []float64{1e-300, 1e-9, 0.001, 0.3, 1, 3, 7.5, 999.9, 100000} {
		for _, burst := range []int{1, 2, 20} {
			t.Run(fmt.Sprint(perSecond, "/", burst), func(t *testing.T) {
				c := &clock{time.Unix(1_700_000_000, 0)}
				l := New(Config{PerSecond: perSecond, Burst: burst}, c.now)
				for range burst {
					l.Allow("m", "test")
				}
				for _, step := range []time.Duration{0, time.Nanosecond, time.Microsecond} {
					c.t = c.t.Add(step)
					if ok, retry := l.Allow("m", "test"); !ok && retry < 1 {
						t.Fatalf("limited with Retry-After %d", retry)
					}
				}
			})
		}
	}
}

func TestManyMerchantsAreEvictedWhenIdle(t *testing.T) {
	c := &clock{time.Unix(1_700_000_000, 0)}
	l := New(Config{PerSecond: 10, Burst: 20}, c.now)
	for i := range 100_000 {
		l.Allow(fmt.Sprint("m", i), "test")
	}
	c.t = c.t.Add(idleAfter)
	l.Allow("fresh", "test")
	if len(l.buckets) != 1 {
		t.Fatalf("%d buckets after idle sweep, want 1", len(l.buckets))
	}
}
