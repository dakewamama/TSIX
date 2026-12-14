package subscriptions

import (
	"context"
	"sort"
	"sync"
	"time"
)

// Store persists plans, subscriptions, and per-cycle collection records.
type Store interface {
	CreatePlan(ctx context.Context, plan Plan) error
	GetPlan(ctx context.Context, planID string) (Plan, error)

	CreateSubscription(ctx context.Context, sub Subscription) error
	GetSubscription(ctx context.Context, subID string) (Subscription, error)
	UpdateSubscription(ctx context.Context, sub Subscription) error
	ListDueSubscriptions(ctx context.Context, now time.Time) ([]Subscription, error)

	GetCycle(ctx context.Context, idempotencyKey string) (BillingCycle, error)
	UpsertCycle(ctx context.Context, cycle BillingCycle) error
	ListCyclesBySubscription(ctx context.Context, subID string) ([]BillingCycle, error)
}

// MemoryStore is a concurrency-safe in-memory Store for unit tests and local development.
type MemoryStore struct {
	mu            sync.RWMutex
	plans         map[string]Plan
	subscriptions map[string]Subscription
	cycles        map[string]BillingCycle
}

func NewMemoryStore() *MemoryStore {
	return &MemoryStore{
		plans:         make(map[string]Plan),
		subscriptions: make(map[string]Subscription),
		cycles:        make(map[string]BillingCycle),
	}
}

func (m *MemoryStore) CreatePlan(_ context.Context, plan Plan) error {
	if err := plan.Validate(); err != nil {
		return err
	}
	m.mu.Lock()
	defer m.mu.Unlock()
	if _, exists := m.plans[plan.ID]; exists {
		return ErrPlanAlreadyExists
	}
	m.plans[plan.ID] = plan
	return nil
}

func (m *MemoryStore) GetPlan(_ context.Context, planID string) (Plan, error) {
	m.mu.RLock()
	defer m.mu.RUnlock()
	plan, ok := m.plans[planID]
	if !ok {
		return Plan{}, ErrPlanNotFound
	}
	return plan, nil
}

func (m *MemoryStore) CreateSubscription(_ context.Context, sub Subscription) error {
	if err := sub.Validate(); err != nil {
		return err
	}
	m.mu.Lock()
	defer m.mu.Unlock()
	if _, exists := m.subscriptions[sub.ID]; exists {
		return ErrSubscriptionExists
	}
	m.subscriptions[sub.ID] = cloneSubscription(sub)
	return nil
}

func (m *MemoryStore) GetSubscription(_ context.Context, subID string) (Subscription, error) {
	m.mu.RLock()
	defer m.mu.RUnlock()
	sub, ok := m.subscriptions[subID]
	if !ok {
		return Subscription{}, ErrSubscriptionNotFound
	}
	return cloneSubscription(sub), nil
}

func (m *MemoryStore) UpdateSubscription(_ context.Context, sub Subscription) error {
	if err := sub.Validate(); err != nil {
		return err
	}
	m.mu.Lock()
	defer m.mu.Unlock()
	if _, exists := m.subscriptions[sub.ID]; !exists {
		return ErrSubscriptionNotFound
	}
	m.subscriptions[sub.ID] = cloneSubscription(sub)
	return nil
}

func (m *MemoryStore) ListDueSubscriptions(_ context.Context, now time.Time) ([]Subscription, error) {
	m.mu.RLock()
	defer m.mu.RUnlock()
	var due []Subscription
	for _, sub := range m.subscriptions {
		if sub.Status != StatusActive && sub.Status != StatusPastDue {
			continue
		}
		if !sub.NextBillingAt.After(now) {
			due = append(due, cloneSubscription(sub))
		}
	}
	sort.Slice(due, func(i, j int) bool {
		if !due[i].NextBillingAt.Equal(due[j].NextBillingAt) {
			return due[i].NextBillingAt.Before(due[j].NextBillingAt)
		}
		return due[i].ID < due[j].ID
	})
	return due, nil
}

func (m *MemoryStore) GetCycle(_ context.Context, idempotencyKey string) (BillingCycle, error) {
	m.mu.RLock()
	defer m.mu.RUnlock()
	c, ok := m.cycles[idempotencyKey]
	if !ok {
		return BillingCycle{}, ErrCycleNotFound
	}
	return cloneCycle(c), nil
}

func (m *MemoryStore) UpsertCycle(_ context.Context, cycle BillingCycle) error {
	m.mu.Lock()
	defer m.mu.Unlock()
	m.cycles[cycle.IdempotencyKey] = cloneCycle(cycle)
	return nil
}

func (m *MemoryStore) ListCyclesBySubscription(_ context.Context, subID string) ([]BillingCycle, error) {
	m.mu.RLock()
	defer m.mu.RUnlock()
	var list []BillingCycle
	for _, c := range m.cycles {
		if c.SubscriptionID == subID {
			list = append(list, cloneCycle(c))
		}
	}
	sort.Slice(list, func(i, j int) bool {
		return list[i].PeriodIndex < list[j].PeriodIndex
	})
	return list, nil
}
