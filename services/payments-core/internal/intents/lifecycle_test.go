package intents

import (
	"context"
	"errors"
	"math/big"
	"testing"
	"time"

	paymentsdb "github.com/dakewamama/TSIX/services/payments-core/internal/gen/sqlc"
	"github.com/dakewamama/TSIX/services/payments-core/internal/ledger"
	"github.com/dakewamama/TSIX/services/payments-core/internal/outbox"
	"github.com/dakewamama/TSIX/services/payments-core/internal/settlement"
	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgconn"
	"github.com/jackc/pgx/v5/pgtype"
)

type memLifecycleStore struct {
	intents map[string]paymentsdb.PaymentsIntentsIntent
	sigs    map[string]string
}

func newMemLifecycleStore() *memLifecycleStore {
	return &memLifecycleStore{
		intents: make(map[string]paymentsdb.PaymentsIntentsIntent),
		sigs:    make(map[string]string),
	}
}

func (m *memLifecycleStore) key(id pgtype.UUID, merchant, mode string) string {
	return merchant + "|" + mode + "|" + id.String()
}

func (m *memLifecycleStore) put(intent paymentsdb.PaymentsIntentsIntent) {
	m.intents[m.key(intent.IntentID, intent.MerchantID, intent.KeyMode)] = intent
}

func (m *memLifecycleStore) GetStoredPaymentIntent(_ context.Context, arg paymentsdb.GetStoredPaymentIntentParams) (paymentsdb.PaymentsIntentsIntent, error) {
	intent, ok := m.intents[m.key(arg.IntentID, arg.MerchantID, arg.KeyMode)]
	if !ok {
		return paymentsdb.PaymentsIntentsIntent{}, pgx.ErrNoRows
	}
	return intent, nil
}

func (m *memLifecycleStore) RecordPaymentConfirmation(_ context.Context, arg paymentsdb.RecordPaymentConfirmationParams) (paymentsdb.PaymentsIntentsIntent, error) {
	k := m.key(arg.IntentID, arg.MerchantID, arg.KeyMode)
	intent, ok := m.intents[k]
	if !ok || intent.Status != StatusRequiresPayment || intent.Version != arg.ExpectedVersion || !arg.ExecutedAt.Time.Before(intent.ExpiresAt.Time) {
		return paymentsdb.PaymentsIntentsIntent{}, pgx.ErrNoRows
	}
	if owner, used := m.sigs[arg.Signature.String]; used && owner != k {
		return paymentsdb.PaymentsIntentsIntent{}, &pgconn.PgError{Code: "23505", ConstraintName: "intents_settlement_signature"}
	}
	m.sigs[arg.Signature.String] = k
	intent.Status = StatusProcessing
	intent.SettlementSignature = arg.Signature
	intent.Version++
	m.intents[k] = intent
	return intent, nil
}

func (m *memLifecycleStore) RecordPaymentFinality(_ context.Context, arg paymentsdb.RecordPaymentFinalityParams) (paymentsdb.PaymentsIntentsIntent, error) {
	k := m.key(arg.IntentID, arg.MerchantID, arg.KeyMode)
	intent, ok := m.intents[k]
	if !ok || intent.Status != StatusProcessing || intent.Version != arg.ExpectedVersion || intent.SettlementSignature.String != arg.Signature.String {
		return paymentsdb.PaymentsIntentsIntent{}, pgx.ErrNoRows
	}
	intent.Status = StatusSucceeded
	intent.Version++
	m.intents[k] = intent
	return intent, nil
}

func (m *memLifecycleStore) ExpireStoredPaymentIntent(_ context.Context, arg paymentsdb.ExpireStoredPaymentIntentParams) (paymentsdb.PaymentsIntentsIntent, error) {
	k := m.key(arg.IntentID, arg.MerchantID, arg.KeyMode)
	intent, ok := m.intents[k]
	if !ok || intent.Status != StatusRequiresPayment || intent.Version != arg.ExpectedVersion || arg.VerifiedUnpaidThrough.Time.Before(intent.ExpiresAt.Time) {
		return paymentsdb.PaymentsIntentsIntent{}, pgx.ErrNoRows
	}
	intent.Status = StatusExpired
	intent.Version++
	m.intents[k] = intent
	return intent, nil
}

type recordedLedgerBatch struct {
	ref     ledger.Reference
	entries []ledger.Entry
}

type memLedger struct {
	batches []recordedLedgerBatch
}

func (l *memLedger) post(_ context.Context, ref ledger.Reference, entries []ledger.Entry) (int64, error) {
	if len(entries) == 0 {
		return 0, errors.New("empty batch")
	}
	sums := map[string]*big.Int{}
	for _, e := range entries {
		v, ok := new(big.Int).SetString(e.Amount, 10)
		if !ok || v.Sign() == 0 {
			return 0, errors.New("invalid zero or non-integer entry")
		}
		if sums[e.Mint] == nil {
			sums[e.Mint] = new(big.Int)
		}
		sums[e.Mint].Add(sums[e.Mint], v)
	}
	for mint, sum := range sums {
		if sum.Sign() != 0 {
			return 0, errors.New("unbalanced ledger batch for mint " + mint)
		}
	}
	l.batches = append(l.batches, recordedLedgerBatch{ref: ref, entries: entries})
	return int64(len(l.batches)), nil
}

func (l *memLedger) accountBalance(account, mint string) *big.Int {
	total := new(big.Int)
	for _, b := range l.batches {
		for _, e := range b.entries {
			if e.Account == account && e.Mint == mint {
				v, _ := new(big.Int).SetString(e.Amount, 10)
				total.Add(total, v)
			}
		}
	}
	return total
}

func (l *memLedger) mintBalance(mint string) *big.Int {
	total := new(big.Int)
	for _, b := range l.batches {
		for _, e := range b.entries {
			if e.Mint == mint {
				v, _ := new(big.Int).SetString(e.Amount, 10)
				total.Add(total, v)
			}
		}
	}
	return total
}

func testStoredIntent(t *testing.T, amount uint64, expiresAt time.Time) paymentsdb.PaymentsIntentsIntent {
	t.Helper()
	id, err := newID(time.Now().UTC())
	if err != nil {
		t.Fatal(err)
	}
	return paymentsdb.PaymentsIntentsIntent{
		IntentID:       id,
		MerchantID:     "merchant-a",
		KeyMode:        "test",
		Amount:         pgtype.Numeric{Int: new(big.Int).SetUint64(amount), Valid: true},
		Asset:          settlement.DevnetMint,
		Network:        "solana-devnet",
		Destination:    "9UMvu1QW8Hqb45LFCu1PRvEWNND84goAeiXTuakBpCWZ",
		IdempotencyKey: "idem-" + id.String(),
		CreatedAt:      pgtype.Timestamptz{Time: time.Now().UTC().Add(-time.Minute), Valid: true},
		ExpiresAt:      pgtype.Timestamptz{Time: expiresAt, Valid: true},
		Status:         StatusRequiresPayment,
		Version:        1,
	}
}

func TestValidTransitionMatrix(t *testing.T) {
	allowed := [][2]string{
		{StatusRequiresPayment, StatusProcessing},
		{StatusRequiresPayment, StatusRequiresAction},
		{StatusRequiresPayment, StatusExpired},
		{StatusRequiresPayment, StatusCanceled},
		{StatusRequiresPayment, StatusFailed},
		{StatusRequiresAction, StatusProcessing},
		{StatusRequiresAction, StatusExpired},
		{StatusProcessing, StatusSucceeded},
		{StatusSucceeded, StatusRefundPending},
		{StatusRefundPending, StatusRefunded},
	}
	for _, pair := range allowed {
		if !ValidTransition(pair[0], pair[1]) {
			t.Fatalf("ValidTransition(%s, %s) = false, want true", pair[0], pair[1])
		}
	}
	forbidden := [][2]string{
		{StatusRequiresPayment, StatusSucceeded},
		{StatusProcessing, StatusFailed},
		{StatusProcessing, StatusExpired},
		{StatusProcessing, StatusCanceled},
		{StatusSucceeded, StatusProcessing},
		{StatusExpired, StatusProcessing},
		{StatusFailed, StatusProcessing},
		{StatusRefunded, StatusSucceeded},
	}
	for _, pair := range forbidden {
		if ValidTransition(pair[0], pair[1]) {
			t.Fatalf("ValidTransition(%s, %s) = true, want false", pair[0], pair[1])
		}
	}
}

func TestLifecycleDirectRouteHappyPathAndLedgerBalance(t *testing.T) {
	cfg := settlement.DevnetConfig()
	store := newMemLifecycleStore()
	led := &memLedger{}
	var events []outbox.Event
	appendFn := func(_ context.Context, ev outbox.Event) (int64, error) {
		events = append(events, ev)
		return int64(len(events)), nil
	}
	svc := NewLifecycle(cfg, store, led.post, appendFn)

	now := time.Now().UTC()
	intent := testStoredIntent(t, 1_000_000, now.Add(time.Hour))
	store.put(intent)

	merchantAuthority := "HsG2hE1rPJCtjkPwrSG1kG45up16GmKnUgBiurnNpmYy"
	route, err := settlement.BuildDirectRoute(cfg, intent.IntentID.Bytes, merchantAuthority, intent.Destination, intent.Asset, 1_000_000, "")
	if err != nil {
		t.Fatal(err)
	}
	sig := settlement.EncodeBase58(make([]byte, 64))
	ev := settlement.ChainEvidence{
		Network:        intent.Network,
		Commitment:     "confirmed",
		Signature:      sig,
		ProgramID:      cfg.ProgramID,
		IntentPDA:      route.IntentPDA,
		MerchantPDA:    route.MerchantPDA,
		Mint:           intent.Asset,
		Destination:    intent.Destination,
		Treasury:       cfg.Treasury,
		Reference:      route.Reference,
		MerchantAmount: route.Split.Net,
		TreasuryAmount: route.Split.Fee,
		ExecutedAt:     now,
	}
	scope := TenantScope{MerchantID: intent.MerchantID, KeyMode: intent.KeyMode}

	processing, err := svc.ObserveDirectSettlement(context.Background(), scope, intent.IntentID, merchantAuthority, ev)
	if err != nil {
		t.Fatalf("confirm failed: %v", err)
	}
	if processing.Status != StatusProcessing || processing.Version != 2 || processing.SettlementSignature.String != sig {
		t.Fatalf("unexpected processing intent: %+v", processing)
	}
	if led.accountBalance("merchant_pending", intent.Asset).Int64() != 997_500 ||
		led.accountBalance("fees", intent.Asset).Int64() != 2_500 ||
		led.accountBalance("payer_clearing", intent.Asset).Int64() != -1_000_000 {
		t.Fatalf("unexpected pending balances")
	}

	ev.Commitment = "finalized"
	succeeded, err := svc.ObserveDirectSettlement(context.Background(), scope, intent.IntentID, merchantAuthority, ev)
	if err != nil {
		t.Fatalf("finalize failed: %v", err)
	}
	if succeeded.Status != StatusSucceeded || succeeded.Version != 3 {
		t.Fatalf("unexpected succeeded intent: %+v", succeeded)
	}
	if led.mintBalance(intent.Asset).Sign() != 0 {
		t.Fatalf("ledger mint %s out of balance: %s", intent.Asset, led.mintBalance(intent.Asset))
	}
	if led.accountBalance("merchant_pending", intent.Asset).Sign() != 0 ||
		led.accountBalance("merchant_available", intent.Asset).Int64() != 997_500 ||
		led.accountBalance("fees", intent.Asset).Int64() != 2_500 ||
		led.accountBalance("payer_clearing", intent.Asset).Int64() != -1_000_000 {
		t.Fatalf("unexpected final ledger balances")
	}
	if len(events) != 2 || events[0].EventType != ProcessingEvent || events[1].EventType != SucceededEvent {
		t.Fatalf("unexpected outbox events: %+v", events)
	}
}

func TestLifecycleDirectFinalityWithoutPriorConfirmation(t *testing.T) {
	cfg := settlement.DevnetConfig()
	store := newMemLifecycleStore()
	led := &memLedger{}
	var events []outbox.Event
	svc := NewLifecycle(cfg, store, led.post, func(_ context.Context, ev outbox.Event) (int64, error) {
		events = append(events, ev)
		return int64(len(events)), nil
	})

	now := time.Now().UTC()
	intent := testStoredIntent(t, 2_000_000, now.Add(time.Hour))
	store.put(intent)

	merchantAuthority := "HsG2hE1rPJCtjkPwrSG1kG45up16GmKnUgBiurnNpmYy"
	route, err := settlement.BuildDirectRoute(cfg, intent.IntentID.Bytes, merchantAuthority, intent.Destination, intent.Asset, 2_000_000, "")
	if err != nil {
		t.Fatal(err)
	}
	sigBytes := make([]byte, 64)
	sigBytes[0] = 2
	ev := settlement.ChainEvidence{
		Network:        intent.Network,
		Commitment:     "finalized",
		Signature:      settlement.EncodeBase58(sigBytes),
		ProgramID:      cfg.ProgramID,
		IntentPDA:      route.IntentPDA,
		MerchantPDA:    route.MerchantPDA,
		Mint:           intent.Asset,
		Destination:    intent.Destination,
		Treasury:       cfg.Treasury,
		Reference:      route.Reference,
		MerchantAmount: route.Split.Net,
		TreasuryAmount: route.Split.Fee,
		ExecutedAt:     now,
	}
	succeeded, err := svc.ObserveDirectSettlement(context.Background(), TenantScope{MerchantID: intent.MerchantID, KeyMode: intent.KeyMode}, intent.IntentID, merchantAuthority, ev)
	if err != nil {
		t.Fatalf("direct finality failed: %v", err)
	}
	if succeeded.Status != StatusSucceeded || succeeded.Version != 3 {
		t.Fatalf("got status=%s v%d, want succeeded v3", succeeded.Status, succeeded.Version)
	}
	if led.mintBalance(intent.Asset).Sign() != 0 || led.accountBalance("merchant_available", intent.Asset).Int64() != 1_995_000 {
		t.Fatalf("unexpected ledger state after direct finality")
	}
	if len(events) != 2 || events[0].EventType != ProcessingEvent || events[1].EventType != SucceededEvent {
		t.Fatalf("expected processing + succeeded events, got %+v", events)
	}
}

func TestLifecycleUnresolvedPlainTransferNeverMarksFailed(t *testing.T) {
	cfg := settlement.DevnetConfig()
	store := newMemLifecycleStore()
	led := &memLedger{}
	var events []outbox.Event
	svc := NewLifecycle(cfg, store, led.post, func(_ context.Context, ev outbox.Event) (int64, error) {
		events = append(events, ev)
		return int64(len(events)), nil
	})

	now := time.Now().UTC()
	intent := testStoredIntent(t, 1_000_000, now.Add(time.Hour))
	store.put(intent)

	merchantAuthority := "HsG2hE1rPJCtjkPwrSG1kG45up16GmKnUgBiurnNpmYy"
	route, err := settlement.BuildDirectRoute(cfg, intent.IntentID.Bytes, merchantAuthority, intent.Destination, intent.Asset, 1_000_000, "")
	if err != nil {
		t.Fatal(err)
	}
	sigBytes := make([]byte, 64)
	sigBytes[0] = 3
	ev := settlement.ChainEvidence{
		Network:        intent.Network,
		Commitment:     "finalized",
		Signature:      settlement.EncodeBase58(sigBytes),
		ProgramID:      settlement.TokenProgramID,
		IntentPDA:      route.IntentPDA,
		MerchantPDA:    route.MerchantPDA,
		Mint:           intent.Asset,
		Destination:    intent.Destination,
		Treasury:       cfg.Treasury,
		Reference:      route.Reference,
		MerchantAmount: 1_000_000,
		TreasuryAmount: 0,
		ExecutedAt:     now,
	}
	got, err := svc.ObserveDirectSettlement(context.Background(), TenantScope{MerchantID: intent.MerchantID, KeyMode: intent.KeyMode}, intent.IntentID, merchantAuthority, ev)
	if !errors.Is(err, ErrUnresolved) {
		t.Fatalf("err = %v, want ErrUnresolved", err)
	}
	if got.Status != StatusRequiresPayment || got.Version != 1 || got.SettlementSignature.Valid {
		t.Fatalf("unresolved movement mutated intent: %+v", got)
	}
	if len(led.batches) != 0 {
		t.Fatalf("unresolved movement posted %d ledger batches, want 0", len(led.batches))
	}
	if len(events) != 1 || events[0].EventType != UnresolvedEvent {
		t.Fatalf("expected 1 unresolved outbox event, got %+v", events)
	}
}

func TestLifecycleSignatureReuseAndExpiry(t *testing.T) {
	cfg := settlement.DevnetConfig()
	cfg.FeeBps = 0
	store := newMemLifecycleStore()
	led := &memLedger{}
	var events []outbox.Event
	svc := NewLifecycle(cfg, store, led.post, func(_ context.Context, ev outbox.Event) (int64, error) {
		events = append(events, ev)
		return int64(len(events)), nil
	})

	now := time.Now().UTC()
	first := testStoredIntent(t, 500_000, now.Add(time.Hour))
	second := testStoredIntent(t, 500_000, now.Add(time.Hour))
	store.put(first)
	store.put(second)

	merchantAuthority := "HsG2hE1rPJCtjkPwrSG1kG45up16GmKnUgBiurnNpmYy"
	route1, _ := settlement.BuildDirectRoute(cfg, first.IntentID.Bytes, merchantAuthority, first.Destination, first.Asset, 500_000, "")
	route2, _ := settlement.BuildDirectRoute(cfg, second.IntentID.Bytes, merchantAuthority, second.Destination, second.Asset, 500_000, "")
	sigBytes := make([]byte, 64)
	sigBytes[0] = 9
	reusedSig := settlement.EncodeBase58(sigBytes)

	ev1 := settlement.ChainEvidence{
		Network: first.Network, Commitment: "confirmed", Signature: reusedSig,
		ProgramID: cfg.ProgramID, IntentPDA: route1.IntentPDA, MerchantPDA: route1.MerchantPDA,
		Mint: first.Asset, Destination: first.Destination, Treasury: cfg.Treasury,
		Reference: route1.Reference, MerchantAmount: 500_000, TreasuryAmount: 0, ExecutedAt: now,
	}
	scope := TenantScope{MerchantID: first.MerchantID, KeyMode: first.KeyMode}
	if _, err := svc.ObserveDirectSettlement(context.Background(), scope, first.IntentID, merchantAuthority, ev1); err != nil {
		t.Fatalf("first confirmation failed: %v", err)
	}
	// Zero-fee confirmation must omit zero-amount fees entry and still balance.
	if len(led.batches) != 1 || len(led.batches[0].entries) != 2 {
		t.Fatalf("zero-fee confirmation entries = %+v, want 2 entries", led.batches)
	}

	ev2 := ev1
	ev2.IntentPDA = route2.IntentPDA
	ev2.Reference = route2.Reference
	if _, err := svc.ObserveDirectSettlement(context.Background(), scope, second.IntentID, merchantAuthority, ev2); !errors.Is(err, ErrSignatureReused) {
		t.Fatalf("reused signature error = %v, want ErrSignatureReused", err)
	}

	// Premature expiry is refused.
	if _, err := svc.Expire(context.Background(), scope, second.IntentID, now.Add(30*time.Minute)); !errors.Is(err, ErrInvalidTransition) {
		t.Fatalf("premature expiry error = %v, want ErrInvalidTransition", err)
	}
	// Valid expiry succeeds.
	expired, err := svc.Expire(context.Background(), scope, second.IntentID, now.Add(2*time.Hour))
	if err != nil || expired.Status != StatusExpired || expired.Version != 2 {
		t.Fatalf("expiry failed: %+v, %v", expired, err)
	}
	// Cannot expire a processing intent.
	if _, err := svc.Expire(context.Background(), scope, first.IntentID, now.Add(2*time.Hour)); !errors.Is(err, ErrInvalidTransition) {
		t.Fatalf("expiring processing intent error = %v, want ErrInvalidTransition", err)
	}
}
