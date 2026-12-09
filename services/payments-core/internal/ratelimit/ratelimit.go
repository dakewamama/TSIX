// Package ratelimit limits requests per authenticated merchant and key mode with an in-process token bucket.
package ratelimit

import (
	"math"
	"sync"
	"time"

	"golang.org/x/time/rate"
)

const idleAfter = 10 * time.Minute

type Config struct {
	PerSecond float64
	Burst     int
}

type key struct {
	merchantID string
	mode       string
}

type bucket struct {
	limiter  *rate.Limiter
	lastSeen time.Time
}

type Limiter struct {
	config    Config
	now       func() time.Time
	mu        sync.Mutex
	buckets   map[key]*bucket
	lastSweep time.Time
}

func New(config Config, now func() time.Time) *Limiter {
	if now == nil {
		now = time.Now
	}
	return &Limiter{config: config, now: now, buckets: make(map[key]*bucket), lastSweep: now()}
}

// Allow takes one token for the merchant and mode. When none is available it
// returns false and the whole seconds to wait, never less than one.
func (l *Limiter) Allow(merchantID, mode string) (bool, int) {
	now := l.now()
	l.mu.Lock()
	defer l.mu.Unlock()
	l.sweep(now)
	k := key{merchantID, mode}
	b, ok := l.buckets[k]
	if !ok {
		b = &bucket{limiter: rate.NewLimiter(rate.Limit(l.config.PerSecond), l.config.Burst)}
		l.buckets[k] = b
	}
	b.lastSeen = now
	reservation := b.limiter.ReserveN(now, 1)
	if !reservation.OK() {
		return false, 1
	}
	delay := reservation.DelayFrom(now)
	if delay <= 0 {
		return true, 0
	}
	reservation.CancelAt(now)
	return false, max(1, int(math.Ceil(delay.Seconds())))
}

func (l *Limiter) sweep(now time.Time) {
	if now.Sub(l.lastSweep) < idleAfter {
		return
	}
	l.lastSweep = now
	for k, b := range l.buckets {
		if now.Sub(b.lastSeen) >= idleAfter && b.limiter.TokensAt(now) >= float64(l.config.Burst) {
			delete(l.buckets, k)
		}
	}
}
