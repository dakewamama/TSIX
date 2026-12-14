package ingest

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"math/big"
	"net/http"
	"net/http/httptest"
	"strconv"
	"strings"
	"testing"
	"time"

	paymentsdb "github.com/dakewamama/TSIX/services/payments-core/internal/gen/sqlc"
	"github.com/dakewamama/TSIX/services/payments-core/internal/intents"
	"github.com/dakewamama/TSIX/services/payments-core/internal/ledger"
	"github.com/dakewamama/TSIX/services/payments-core/internal/outbox"
	"github.com/dakewamama/TSIX/services/payments-core/internal/settlement"
	"github.com/dakewamama/TSIX/services/payments-core/internal/webhooks"
	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgconn"
	"github.com/jackc/pgx/v5/pgtype"
)

const (
	testMerchantID        = "merchant-ingest"
	testKeyMode           = "test"
	testMerchantAuthority = "HsG2hE1rPJCtjkPwrSG1kG45up16GmKnUgBiurnNpmYy"
	testDestination       = "9UMvu1QW8Hqb45LFCu1PRvEWNND84goAeiXTuakBpCWZ"
)

type memIntentStore struct {
	intents map[string]paymentsdb.PaymentsIntentsIntent
	sigs    map[string]string
	byRef   map[string]ResolvedIntent
	bySig   map[string]ResolvedIntent
}

func newMemIntentStore() *memIntentStore {
	return &memIntentStore{
		intents: make(map[string]paymentsdb.PaymentsIntentsIntent),
		sigs:    make(map[string]string),
		byRef:   make(map[string]ResolvedIntent),
		bySig:   make(map[string]ResolvedIntent),
	}
}

func (m *memIntentStore) key(id pgtype.UUID, merchant, mode string) string {
	return merchant + "|" + mode + "|" + id.String()
}

func (m *memIntentStore) put(intent paymentsdb.PaymentsIntentsIntent, reference, merchantAuthority string) {
	m.intents[m.key(intent.IntentID, intent.MerchantID, intent.KeyMode)] = intent
	m.byRef[intent.Network+"|"+reference] = ResolvedIntent{
		Scope:             intents.TenantScope{MerchantID: intent.MerchantID, KeyMode: intent.KeyMode},
		IntentID:          intent.IntentID,
		MerchantAuthority: merchantAuthority,
	}
}

func (m *memIntentStore) ResolveByReference(_ context.Context, network, reference string) (ResolvedIntent, error) {
	r, ok := m.byRef[network+"|"+reference]
	if !ok {
		return ResolvedIntent{}, intents.ErrNotFound
	}
	return r, nil
}

func (m *memIntentStore) ResolveBySignature(_ context.Context, network, signature string) (ResolvedIntent, error) {
	r, ok := m.bySig[network+"|"+signature]
	if !ok {
		return ResolvedIntent{}, intents.ErrNotFound
	}
	return r, nil
}

func (m *memIntentStore) GetStoredPaymentIntent(_ context.Context, arg paymentsdb.GetStoredPaymentIntentParams) (paymentsdb.PaymentsIntentsIntent, error) {
	intent, ok := m.intents[m.key(arg.IntentID, arg.MerchantID, arg.KeyMode)]
	if !ok {
		return paymentsdb.PaymentsIntentsIntent{}, pgx.ErrNoRows
	}
	return intent, nil
}

func (m *memIntentStore) RecordPaymentConfirmation(_ context.Context, arg paymentsdb.RecordPaymentConfirmationParams) (paymentsdb.PaymentsIntentsIntent, error) {
	k := m.key(arg.IntentID, arg.MerchantID, arg.KeyMode)
	intent, ok := m.intents[k]
	if !ok || intent.Status != intents.StatusRequiresPayment || intent.Version != arg.ExpectedVersion || !arg.ExecutedAt.Time.Before(intent.ExpiresAt.Time) {
		return paymentsdb.PaymentsIntentsIntent{}, pgx.ErrNoRows
	}
	if owner, used := m.sigs[arg.Signature.String]; used && owner != k {
		return paymentsdb.PaymentsIntentsIntent{}, &pgconn.PgError{Code: "23505", ConstraintName: "intents_settlement_signature"}
	}
	m.sigs[arg.Signature.String] = k
	intent.Status = intents.StatusProcessing
	intent.SettlementSignature = arg.Signature
	intent.Version++
	m.intents[k] = intent
	m.bySig[intent.Network+"|"+arg.Signature.String] = ResolvedIntent{
		Scope:             intents.TenantScope{MerchantID: intent.MerchantID, KeyMode: intent.KeyMode},
		IntentID:          intent.IntentID,
		MerchantAuthority: testMerchantAuthority,
	}
	return intent, nil
}

func (m *memIntentStore) RecordPaymentFinality(_ context.Context, arg paymentsdb.RecordPaymentFinalityParams) (paymentsdb.PaymentsIntentsIntent, error) {
	k := m.key(arg.IntentID, arg.MerchantID, arg.KeyMode)
	intent, ok := m.intents[k]
	if !ok || intent.Status != intents.StatusProcessing || intent.Version != arg.ExpectedVersion || intent.SettlementSignature.String != arg.Signature.String {
		return paymentsdb.PaymentsIntentsIntent{}, pgx.ErrNoRows
	}
	intent.Status = intents.StatusSucceeded
	intent.Version++
	m.intents[k] = intent
	return intent, nil
}

func (m *memIntentStore) ExpireStoredPaymentIntent(_ context.Context, arg paymentsdb.ExpireStoredPaymentIntentParams) (paymentsdb.PaymentsIntentsIntent, error) {
	k := m.key(arg.IntentID, arg.MerchantID, arg.KeyMode)
	intent, ok := m.intents[k]
	if !ok || intent.Status != intents.StatusRequiresPayment || intent.Version != arg.ExpectedVersion || arg.VerifiedUnpaidThrough.Time.Before(intent.ExpiresAt.Time) {
		return paymentsdb.PaymentsIntentsIntent{}, pgx.ErrNoRows
	}
	intent.Status = intents.StatusExpired
	intent.Version++
	m.intents[k] = intent
	return intent, nil
}

type memDedupeStore struct {
	records map[DedupeKey]DedupeRecord
}

func newMemDedupeStore() *memDedupeStore {
	return &memDedupeStore{records: make(map[DedupeKey]DedupeRecord)}
}

func (m *memDedupeStore) Get(_ context.Context, key DedupeKey) (DedupeRecord, bool, error) {
	rec, ok := m.records[key]
	return rec, ok, nil
}

func (m *memDedupeStore) Record(_ context.Context, key DedupeKey, commitment Commitment, digest [32]byte) error {
	rec := m.records[key]
	rec.Key = key
	d := digest
	switch commitment {
	case CommitmentConfirmed:
		rec.ConfirmedDigest = &d
		if rec.Highest == "" {
			rec.Highest = CommitmentConfirmed
		}
	case CommitmentFinalized:
		rec.FinalizedDigest = &d
		rec.Highest = CommitmentFinalized
	case CommitmentReversed:
		rec.ReversedDigest = &d
		rec.Highest = CommitmentReversed
	}
	m.records[key] = rec
	return nil
}

type memBreakStore struct {
	breaks []ReconciliationBreak
}

func (m *memBreakStore) OpenBreak(_ context.Context, brk ReconciliationBreak) (ReconciliationBreak, error) {
	m.breaks = append(m.breaks, brk)
	return brk, nil
}

type memLedgerBatch struct {
	ref     ledger.Reference
	entries []ledger.Entry
}

type memLedger struct {
	batches []memLedgerBatch
	byRef   map[string]int64
}

func newMemLedger() *memLedger {
	return &memLedger{byRef: make(map[string]int64)}
}

func (l *memLedger) post(_ context.Context, ref ledger.Reference, entries []ledger.Entry) (int64, error) {
	if len(entries) == 0 {
		return 0, errors.New("empty batch")
	}
	k := ref.MerchantID + "|" + ref.Mode + "|" + ref.Value
	if existingID, ok := l.byRef[k]; ok {
		return existingID, nil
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
	l.batches = append(l.batches, memLedgerBatch{ref: ref, entries: entries})
	id := int64(len(l.batches))
	l.byRef[k] = id
	return id, nil
}

func (l *memLedger) accountBalance(account, mint string) int64 {
	total := new(big.Int)
	for _, b := range l.batches {
		for _, e := range b.entries {
			if e.Account == account && e.Mint == mint {
				v, _ := new(big.Int).SetString(e.Amount, 10)
				total.Add(total, v)
			}
		}
	}
	return total.Int64()
}

func (l *memLedger) mintBalance(mint string) int64 {
	total := new(big.Int)
	for _, b := range l.batches {
		for _, e := range b.entries {
			if e.Mint == mint {
				v, _ := new(big.Int).SetString(e.Amount, 10)
				total.Add(total, v)
			}
		}
	}
	return total.Int64()
}

type testHarness struct {
	cfg       settlement.Config
	key       []byte
	secret    string
	now       time.Time
	store     *memIntentStore
	dedupe    *memDedupeStore
	breaks    *memBreakStore
	ledger    *memLedger
	outbox    []outbox.Event
	processor *Processor
	handler   *Handler
}

func newHarness(t *testing.T) *testHarness {
	t.Helper()
	cfg := settlement.DevnetConfig()
	key := bytes.Repeat([]byte{0x42}, 32)
	secret := webhooks.EncodeSecret(key)
	now := time.Date(2026, 4, 12, 12, 0, 0, 0, time.UTC)

	store := newMemIntentStore()
	dedupe := newMemDedupeStore()
	breaks := &memBreakStore{}
	led := newMemLedger()
	h := &testHarness{
		cfg:    cfg,
		key:    key,
		secret: secret,
		now:    now,
		store:  store,
		dedupe: dedupe,
		breaks: breaks,
		ledger: led,
	}
	appendFn := func(_ context.Context, ev outbox.Event) (int64, error) {
		h.outbox = append(h.outbox, ev)
		return int64(len(h.outbox)), nil
	}
	lifecycle := intents.NewLifecycle(cfg, store, led.post, appendFn)
	proc, err := NewProcessor(cfg, lifecycle, store, store, dedupe, breaks, led.post, appendFn)
	if err != nil {
		t.Fatal(err)
	}
	proc.now = func() time.Time { return h.now }
	handler, err := NewHandler(secret, proc, WithClock(func() time.Time { return h.now }))
	if err != nil {
		t.Fatal(err)
	}
	h.processor = proc
	h.handler = handler
	return h
}

func (h *testHarness) addIntent(t *testing.T, seed byte, gross uint64) (paymentsdb.PaymentsIntentsIntent, settlement.DirectRoute) {
	t.Helper()
	var idBytes [16]byte
	for i := range idBytes {
		idBytes[i] = seed + byte(i)
	}
	id := pgtype.UUID{Bytes: idBytes, Valid: true}
	route, err := settlement.BuildDirectRoute(h.cfg, idBytes, testMerchantAuthority, testDestination, h.cfg.Mint, gross, "")
	if err != nil {
		t.Fatal(err)
	}
	intent := paymentsdb.PaymentsIntentsIntent{
		IntentID:       id,
		MerchantID:     testMerchantID,
		KeyMode:        testKeyMode,
		Amount:         pgtype.Numeric{Int: new(big.Int).SetUint64(gross), Valid: true},
		Asset:          h.cfg.Mint,
		Network:        "solana-devnet",
		Destination:    testDestination,
		IdempotencyKey: "idem-" + id.String(),
		CreatedAt:      pgtype.Timestamptz{Time: h.now.Add(-time.Minute), Valid: true},
		ExpiresAt:      pgtype.Timestamptz{Time: h.now.Add(time.Hour), Valid: true},
		Status:         intents.StatusRequiresPayment,
		Version:        1,
	}
	h.store.put(intent, route.Reference, testMerchantAuthority)
	return intent, route
}

func makeSig(seed byte) string {
	b := make([]byte, 64)
	for i := range b {
		b[i] = seed + byte(i%17)
	}
	return settlement.EncodeBase58(b)
}

func makeWebhookID(sig string, ix uint32, commitment Commitment) string {
	sum := sha256.Sum256([]byte(sig + ":" + strconv.FormatUint(uint64(ix), 10)))
	return hex.EncodeToString(sum[:]) + "-" + string(commitment)
}

func (h *testHarness) settlementBody(t *testing.T, commitment Commitment, sig string, ix uint32, route settlement.DirectRoute, programID string) []byte {
	t.Helper()
	inner := uint32(0)
	wire := WireDelivery{
		Commitment: commitment,
		Event: WireEvent{
			Type:      EventTypePaymentExecuted,
			Version:   1,
			Network:   "solana-devnet",
			Program:   programID,
			Signature: sig,
			Slot:      "345678901",
			Source: Source{
				Kind:             "inner_instruction",
				InstructionIndex: &ix,
				InnerIndex:       &inner,
			},
			Data: EventData{
				IntentPDA:      route.IntentPDA,
				MerchantPDA:    route.MerchantPDA,
				Mint:           route.Mint,
				Destination:    route.Destination,
				Treasury:       route.Treasury,
				Reference:      route.Reference,
				MerchantAmount: strconv.FormatUint(route.Split.Net, 10),
				TreasuryAmount: strconv.FormatUint(route.Split.Fee, 10),
				ExecutedAt:     h.now.Format(time.RFC3339Nano),
			},
		},
	}
	raw, err := json.Marshal(wire)
	if err != nil {
		t.Fatal(err)
	}
	return raw
}

func (h *testHarness) reversalBody(t *testing.T, sig string, ix uint32, reference, reason string) []byte {
	t.Helper()
	inner := uint32(0)
	wire := WireDelivery{
		Commitment: CommitmentReversed,
		Event: WireEvent{
			Type:      EventTypeSignatureReversed,
			Version:   1,
			Network:   "solana-devnet",
			Signature: sig,
			Slot:      "345678901",
			Source: Source{
				Kind:             "inner_instruction",
				InstructionIndex: &ix,
				InnerIndex:       &inner,
			},
			Data: EventData{
				Reference:  reference,
				Reason:     reason,
				ExecutedAt: h.now.Format(time.RFC3339Nano),
			},
		},
	}
	raw, err := json.Marshal(wire)
	if err != nil {
		t.Fatal(err)
	}
	return raw
}

func (h *testHarness) postSigned(t *testing.T, id string, body []byte) *httptest.ResponseRecorder {
	t.Helper()
	ts := h.now.Unix()
	req := httptest.NewRequest(http.MethodPost, "/internal/chain-events", bytes.NewReader(body))
	req.Header.Set("Content-Type", "application/json")
	req.Header.Set("Webhook-Id", id)
	req.Header.Set("Webhook-Timestamp", strconv.FormatInt(ts, 10))
	req.Header.Set("Webhook-Signature", webhooks.Sign(h.key, id, ts, body))
	rec := httptest.NewRecorder()
	h.handler.ServeHTTP(rec, req)
	return rec
}

func TestConfirmedThenFinalizedAdvancesIntentAndLedger(t *testing.T) {
	h := newHarness(t)
	intent, route := h.addIntent(t, 1, 1_000_000)
	sig := makeSig(1)

	confirmedBody := h.settlementBody(t, CommitmentConfirmed, sig, 2, route, h.cfg.ProgramID)
	rec := h.postSigned(t, makeWebhookID(sig, 2, CommitmentConfirmed), confirmedBody)
	if rec.Code != http.StatusNoContent {
		t.Fatalf("confirmed delivery status = %d, want 204", rec.Code)
	}

	got, err := h.store.GetStoredPaymentIntent(context.Background(), paymentsdb.GetStoredPaymentIntentParams{
		IntentID: intent.IntentID, MerchantID: testMerchantID, KeyMode: testKeyMode,
	})
	if err != nil {
		t.Fatal(err)
	}
	if got.Status != intents.StatusProcessing || got.Version != 2 || got.SettlementSignature.String != sig {
		t.Fatalf("after confirmed: got %+v, want processing v2", got)
	}
	if h.ledger.accountBalance("merchant_pending", h.cfg.Mint) != 997_500 ||
		h.ledger.accountBalance("merchant_available", h.cfg.Mint) != 0 ||
		h.ledger.accountBalance("fees", h.cfg.Mint) != 2_500 ||
		h.ledger.accountBalance("payer_clearing", h.cfg.Mint) != -1_000_000 {
		t.Fatalf("unexpected ledger balances after confirmed")
	}

	finalizedBody := h.settlementBody(t, CommitmentFinalized, sig, 2, route, h.cfg.ProgramID)
	rec = h.postSigned(t, makeWebhookID(sig, 2, CommitmentFinalized), finalizedBody)
	if rec.Code != http.StatusNoContent {
		t.Fatalf("finalized delivery status = %d, want 204", rec.Code)
	}

	got, err = h.store.GetStoredPaymentIntent(context.Background(), paymentsdb.GetStoredPaymentIntentParams{
		IntentID: intent.IntentID, MerchantID: testMerchantID, KeyMode: testKeyMode,
	})
	if err != nil {
		t.Fatal(err)
	}
	if got.Status != intents.StatusSucceeded || got.Version != 3 {
		t.Fatalf("after finalized: got %s v%d, want succeeded v3", got.Status, got.Version)
	}
	if h.ledger.mintBalance(h.cfg.Mint) != 0 ||
		h.ledger.accountBalance("merchant_pending", h.cfg.Mint) != 0 ||
		h.ledger.accountBalance("merchant_available", h.cfg.Mint) != 997_500 ||
		h.ledger.accountBalance("fees", h.cfg.Mint) != 2_500 ||
		h.ledger.accountBalance("payer_clearing", h.cfg.Mint) != -1_000_000 {
		t.Fatalf("unexpected ledger balances after finalized")
	}
	if len(h.outbox) != 2 || h.outbox[0].EventType != intents.ProcessingEvent || h.outbox[1].EventType != intents.SucceededEvent {
		t.Fatalf("unexpected outbox events: %+v", h.outbox)
	}
}

func TestDuplicateDeliveriesHaveZeroSideEffects(t *testing.T) {
	h := newHarness(t)
	intent, route := h.addIntent(t, 2, 1_000_000)
	sig := makeSig(2)

	confirmedID := makeWebhookID(sig, 1, CommitmentConfirmed)
	confirmedBody := h.settlementBody(t, CommitmentConfirmed, sig, 1, route, h.cfg.ProgramID)
	if code := h.postSigned(t, confirmedID, confirmedBody).Code; code != http.StatusNoContent {
		t.Fatalf("first confirmed status = %d, want 204", code)
	}
	// Duplicate confirmed delivery on same (signature, instruction_index).
	if code := h.postSigned(t, confirmedID, confirmedBody).Code; code != http.StatusNoContent {
		t.Fatalf("duplicate confirmed status = %d, want 204", code)
	}
	if len(h.ledger.batches) != 1 || len(h.outbox) != 1 {
		t.Fatalf("duplicate confirmed caused side effects: batches=%d outbox=%d", len(h.ledger.batches), len(h.outbox))
	}

	// Conflicting payload on same (signature, instruction_index, commitment) fails closed with 409.
	conflictingBody := bytes.Replace(confirmedBody, []byte("345678901"), []byte("345678999"), 1)
	if code := h.postSigned(t, confirmedID, conflictingBody).Code; code != http.StatusConflict {
		t.Fatalf("conflicting confirmed payload status = %d, want 409", code)
	}

	// Advance to finalized, then replay finalized and stale confirmed.
	finalizedID := makeWebhookID(sig, 1, CommitmentFinalized)
	finalizedBody := h.settlementBody(t, CommitmentFinalized, sig, 1, route, h.cfg.ProgramID)
	if code := h.postSigned(t, finalizedID, finalizedBody).Code; code != http.StatusNoContent {
		t.Fatalf("first finalized status = %d, want 204", code)
	}
	if code := h.postSigned(t, finalizedID, finalizedBody).Code; code != http.StatusNoContent {
		t.Fatalf("duplicate finalized status = %d, want 204", code)
	}
	if code := h.postSigned(t, confirmedID, confirmedBody).Code; code != http.StatusNoContent {
		t.Fatalf("stale confirmed after finalized status = %d, want 204", code)
	}
	if len(h.ledger.batches) != 2 || len(h.outbox) != 2 {
		t.Fatalf("replays after finalized caused side effects: batches=%d outbox=%d", len(h.ledger.batches), len(h.outbox))
	}

	got, _ := h.store.GetStoredPaymentIntent(context.Background(), paymentsdb.GetStoredPaymentIntentParams{
		IntentID: intent.IntentID, MerchantID: testMerchantID, KeyMode: testKeyMode,
	})
	if got.Status != intents.StatusSucceeded || got.Version != 3 {
		t.Fatalf("intent mutated unexpectedly: %s v%d", got.Status, got.Version)
	}

	// Same signature with a DIFFERENT instruction_index is not treated as a
	// duplicate of instruction_index 1 (proves key is (signature, instruction_index)).
	otherIntent, otherRoute := h.addIntent(t, 3, 500_000)
	_ = otherIntent
	otherIxBody := h.settlementBody(t, CommitmentConfirmed, sig, 3, otherRoute, h.cfg.ProgramID)
	// Lifecycle rejects signature reuse across intents with ErrSignatureReused -> 409,
	// proving it was NOT short-circuited as a duplicate by instruction_index 1.
	if code := h.postSigned(t, makeWebhookID(sig, 3, CommitmentConfirmed), otherIxBody).Code; code != http.StatusConflict {
		t.Fatalf("different instruction_index on same signature status = %d, want 409 (ErrSignatureReused)", code)
	}
}

func TestDisappearedSignatureOpensBreakAndReversesPendingLedger(t *testing.T) {
	t.Run("via_signed_reversal_delivery", func(t *testing.T) {
		h := newHarness(t)
		intent, route := h.addIntent(t, 10, 1_000_000)
		sig := makeSig(10)

		confirmedBody := h.settlementBody(t, CommitmentConfirmed, sig, 0, route, h.cfg.ProgramID)
		if code := h.postSigned(t, makeWebhookID(sig, 0, CommitmentConfirmed), confirmedBody).Code; code != http.StatusNoContent {
			t.Fatalf("confirmed status = %d, want 204", code)
		}

		revID := makeWebhookID(sig, 0, CommitmentReversed)
		revBody := h.reversalBody(t, sig, 0, route.Reference, "fork dropped slot 345678901 before finality")
		if code := h.postSigned(t, revID, revBody).Code; code != http.StatusNoContent {
			t.Fatalf("reversal status = %d, want 204", code)
		}

		// Intent must remain processing (never silently marked failed).
		got, err := h.store.GetStoredPaymentIntent(context.Background(), paymentsdb.GetStoredPaymentIntentParams{
			IntentID: intent.IntentID, MerchantID: testMerchantID, KeyMode: testKeyMode,
		})
		if err != nil {
			t.Fatal(err)
		}
		if got.Status != intents.StatusProcessing || got.Version != 2 {
			t.Fatalf("after fork reversal intent = %s v%d, want processing v2", got.Status, got.Version)
		}

		// Append-only reversing transaction zeroes out all accounts cleanly.
		if len(h.ledger.batches) != 2 {
			t.Fatalf("ledger batches = %d, want 2 (confirm + reversal)", len(h.ledger.batches))
		}
		if h.ledger.mintBalance(h.cfg.Mint) != 0 ||
			h.ledger.accountBalance("payer_clearing", h.cfg.Mint) != 0 ||
			h.ledger.accountBalance("merchant_pending", h.cfg.Mint) != 0 ||
			h.ledger.accountBalance("merchant_available", h.cfg.Mint) != 0 ||
			h.ledger.accountBalance("fees", h.cfg.Mint) != 0 {
			t.Fatalf("balances not cleanly reversed: clearing=%d pending=%d available=%d fees=%d",
				h.ledger.accountBalance("payer_clearing", h.cfg.Mint),
				h.ledger.accountBalance("merchant_pending", h.cfg.Mint),
				h.ledger.accountBalance("merchant_available", h.cfg.Mint),
				h.ledger.accountBalance("fees", h.cfg.Mint))
		}

		// Exactly one reconciliation break opened and one break outbox event emitted.
		if len(h.breaks.breaks) != 1 {
			t.Fatalf("breaks opened = %d, want 1", len(h.breaks.breaks))
		}
		brk := h.breaks.breaks[0]
		if brk.Kind != BreakKindMissingOnChain || brk.Status != BreakStatusOpen ||
			brk.Signature != sig || brk.IntentID != intent.IntentID.String() ||
			brk.ExpectedAmount != "1000000" || brk.ReversalLedgerTxID != 2 {
			t.Fatalf("unexpected break record: %+v", brk)
		}
		if len(h.outbox) != 2 || h.outbox[1].EventType != BreakOpenedEvent {
			t.Fatalf("expected reconciliation.break_opened outbox event, got %+v", h.outbox)
		}

		// Duplicate reversal delivery is idempotent (no double reversal or duplicate break).
		if code := h.postSigned(t, revID, revBody).Code; code != http.StatusNoContent {
			t.Fatalf("duplicate reversal status = %d, want 204", code)
		}
		if len(h.ledger.batches) != 2 || len(h.breaks.breaks) != 1 || len(h.outbox) != 2 {
			t.Fatalf("duplicate reversal caused side effects: batches=%d breaks=%d outbox=%d",
				len(h.ledger.batches), len(h.breaks.breaks), len(h.outbox))
		}

		// Late finalized delivery while break is open must fail closed with 409.
		finalizedBody := h.settlementBody(t, CommitmentFinalized, sig, 0, route, h.cfg.ProgramID)
		if code := h.postSigned(t, makeWebhookID(sig, 0, CommitmentFinalized), finalizedBody).Code; code != http.StatusConflict {
			t.Fatalf("finalized after break status = %d, want 409", code)
		}
		if h.ledger.accountBalance("merchant_available", h.cfg.Mint) != 0 {
			t.Fatalf("finalized after break corrupted merchant_available")
		}
	})

	t.Run("via_poller_HandleDisappearedSignature", func(t *testing.T) {
		h := newHarness(t)
		_, route := h.addIntent(t, 11, 2_000_000)
		sig := makeSig(11)

		confirmedBody := h.settlementBody(t, CommitmentConfirmed, sig, 4, route, h.cfg.ProgramID)
		if code := h.postSigned(t, makeWebhookID(sig, 4, CommitmentConfirmed), confirmedBody).Code; code != http.StatusNoContent {
			t.Fatalf("confirmed status = %d, want 204", code)
		}

		res, err := h.processor.HandleDisappearedSignature(context.Background(), DisappearedSignature{
			Network:          "solana-devnet",
			Signature:        sig,
			InstructionIndex: 4,
			ObservedSlot:     345678901,
			Reason:           "getSignatureStatuses returned null past rooted slot",
		})
		if err != nil {
			t.Fatalf("HandleDisappearedSignature failed: %v", err)
		}
		if res.Outcome != OutcomeBreakOpened || res.Break == nil || res.Break.Kind != BreakKindMissingOnChain {
			t.Fatalf("unexpected result: %+v", res)
		}
		if h.ledger.accountBalance("merchant_pending", h.cfg.Mint) != 0 || h.ledger.mintBalance(h.cfg.Mint) != 0 {
			t.Fatalf("ledger balances not reversed")
		}

		// Calling HandleDisappearedSignature a second time is an idempotent no-op.
		dup, err := h.processor.HandleDisappearedSignature(context.Background(), DisappearedSignature{
			Network:          "solana-devnet",
			Signature:        sig,
			InstructionIndex: 4,
			ObservedSlot:     345678901,
		})
		if err != nil || dup.Outcome != OutcomeDuplicate {
			t.Fatalf("second HandleDisappearedSignature = (%+v, %v), want duplicate nil", dup, err)
		}
		if len(h.breaks.breaks) != 1 || len(h.ledger.batches) != 2 {
			t.Fatalf("duplicate disappeared signature mutated state")
		}
	})
}

func TestReversalAfterFinalityRefusedFailClosed(t *testing.T) {
	h := newHarness(t)
	_, route := h.addIntent(t, 12, 1_000_000)
	sig := makeSig(12)

	if code := h.postSigned(t, makeWebhookID(sig, 0, CommitmentConfirmed), h.settlementBody(t, CommitmentConfirmed, sig, 0, route, h.cfg.ProgramID)).Code; code != http.StatusNoContent {
		t.Fatalf("confirmed status = %d, want 204", code)
	}
	if code := h.postSigned(t, makeWebhookID(sig, 0, CommitmentFinalized), h.settlementBody(t, CommitmentFinalized, sig, 0, route, h.cfg.ProgramID)).Code; code != http.StatusNoContent {
		t.Fatalf("finalized status = %d, want 204", code)
	}

	revBody := h.reversalBody(t, sig, 0, route.Reference, "bogus reversal after finality")
	if code := h.postSigned(t, makeWebhookID(sig, 0, CommitmentReversed), revBody).Code; code != http.StatusConflict {
		t.Fatalf("reversal after finality status = %d, want 409", code)
	}
	_, err := h.processor.HandleDisappearedSignature(context.Background(), DisappearedSignature{
		Network: "solana-devnet", Signature: sig, InstructionIndex: 0, ObservedSlot: 345678901,
	})
	if !errors.Is(err, ErrAlreadyFinalized) {
		t.Fatalf("HandleDisappearedSignature after finality err = %v, want ErrAlreadyFinalized", err)
	}
	if h.ledger.accountBalance("merchant_available", h.cfg.Mint) != 997_500 || len(h.breaks.breaks) != 0 {
		t.Fatalf("finalized balances or breaks were mutated")
	}
}

func TestDirectFinalityAndUnresolvedMovement(t *testing.T) {
	t.Run("direct_finality_without_confirmed", func(t *testing.T) {
		h := newHarness(t)
		intent, route := h.addIntent(t, 20, 1_000_000)
		sig := makeSig(20)

		finalBody := h.settlementBody(t, CommitmentFinalized, sig, 0, route, h.cfg.ProgramID)
		if code := h.postSigned(t, makeWebhookID(sig, 0, CommitmentFinalized), finalBody).Code; code != http.StatusNoContent {
			t.Fatalf("direct finalized status = %d, want 204", code)
		}
		// Late confirmed delivery must be a no-op.
		confirmedBody := h.settlementBody(t, CommitmentConfirmed, sig, 0, route, h.cfg.ProgramID)
		if code := h.postSigned(t, makeWebhookID(sig, 0, CommitmentConfirmed), confirmedBody).Code; code != http.StatusNoContent {
			t.Fatalf("late confirmed status = %d, want 204", code)
		}
		got, _ := h.store.GetStoredPaymentIntent(context.Background(), paymentsdb.GetStoredPaymentIntentParams{
			IntentID: intent.IntentID, MerchantID: testMerchantID, KeyMode: testKeyMode,
		})
		if got.Status != intents.StatusSucceeded || got.Version != 3 || h.ledger.accountBalance("merchant_available", h.cfg.Mint) != 997_500 {
			t.Fatalf("unexpected final state: %+v", got)
		}
	})

	t.Run("plain_spl_transfer_opens_unresolved_break", func(t *testing.T) {
		h := newHarness(t)
		intent, route := h.addIntent(t, 21, 1_000_000)
		sig := makeSig(21)

		// Plain SPL token transfer carrying the intent's reference.
		body := h.settlementBody(t, CommitmentFinalized, sig, 0, route, settlement.TokenProgramID)
		id := makeWebhookID(sig, 0, CommitmentFinalized)
		if code := h.postSigned(t, id, body).Code; code != http.StatusAccepted {
			t.Fatalf("unresolved plain transfer status = %d, want 202", code)
		}
		// Duplicate delivery is a no-op (204).
		if code := h.postSigned(t, id, body).Code; code != http.StatusNoContent {
			t.Fatalf("duplicate unresolved transfer status = %d, want 204", code)
		}
		got, _ := h.store.GetStoredPaymentIntent(context.Background(), paymentsdb.GetStoredPaymentIntentParams{
			IntentID: intent.IntentID, MerchantID: testMerchantID, KeyMode: testKeyMode,
		})
		if got.Status != intents.StatusRequiresPayment || len(h.ledger.batches) != 0 || len(h.breaks.breaks) != 1 || h.breaks.breaks[0].Kind != BreakKindUnexpectedOnChain {
			t.Fatalf("unexpected state for unresolved movement: status=%s batches=%d breaks=%+v", got.Status, len(h.ledger.batches), h.breaks.breaks)
		}
	})
}

func TestHandlerRejectsInvalidSignaturesAndMalformedPayloadsFailClosed(t *testing.T) {
	h := newHarness(t)
	_, route := h.addIntent(t, 30, 1_000_000)
	sig := makeSig(30)
	validID := makeWebhookID(sig, 0, CommitmentConfirmed)
	validBody := h.settlementBody(t, CommitmentConfirmed, sig, 0, route, h.cfg.ProgramID)
	ts := h.now.Unix()
	tsStr := strconv.FormatInt(ts, 10)
	validSig := webhooks.Sign(h.key, validID, ts, validBody)

	tests := []struct {
		name     string
		method   string
		id       string
		ts       string
		sigHdr   string
		extraSig string
		body     []byte
		wantCode int
	}{
		{
			name:     "wrong HTTP method",
			method:   http.MethodGet,
			id:       validID,
			ts:       tsStr,
			sigHdr:   validSig,
			body:     validBody,
			wantCode: http.StatusMethodNotAllowed,
		},
		{
			name:     "missing signature header",
			method:   http.MethodPost,
			id:       validID,
			ts:       tsStr,
			sigHdr:   "",
			body:     validBody,
			wantCode: http.StatusUnauthorized,
		},
		{
			name:     "duplicate signature header",
			method:   http.MethodPost,
			id:       validID,
			ts:       tsStr,
			sigHdr:   validSig,
			extraSig: validSig,
			body:     validBody,
			wantCode: http.StatusUnauthorized,
		},
		{
			name:     "invalid webhook id format",
			method:   http.MethodPost,
			id:       "not-a-hex-digest-confirmed",
			ts:       tsStr,
			sigHdr:   webhooks.Sign(h.key, "not-a-hex-digest-confirmed", ts, validBody),
			body:     validBody,
			wantCode: http.StatusUnauthorized,
		},
		{
			name:     "stale timestamp",
			method:   http.MethodPost,
			id:       validID,
			ts:       strconv.FormatInt(h.now.Add(-6*time.Minute).Unix(), 10),
			sigHdr:   webhooks.Sign(h.key, validID, h.now.Add(-6*time.Minute).Unix(), validBody),
			body:     validBody,
			wantCode: http.StatusUnauthorized,
		},
		{
			name:     "future timestamp",
			method:   http.MethodPost,
			id:       validID,
			ts:       strconv.FormatInt(h.now.Add(6*time.Minute).Unix(), 10),
			sigHdr:   webhooks.Sign(h.key, validID, h.now.Add(6*time.Minute).Unix(), validBody),
			body:     validBody,
			wantCode: http.StatusUnauthorized,
		},
		{
			name:     "tampered body",
			method:   http.MethodPost,
			id:       validID,
			ts:       tsStr,
			sigHdr:   validSig,
			body:     append(append([]byte{}, validBody...), ' '),
			wantCode: http.StatusUnauthorized,
		},
		{
			name:     "wrong signing key",
			method:   http.MethodPost,
			id:       validID,
			ts:       tsStr,
			sigHdr:   webhooks.Sign(bytes.Repeat([]byte{0x99}, 32), validID, ts, validBody),
			body:     validBody,
			wantCode: http.StatusUnauthorized,
		},
		{
			name:     "malformed JSON",
			method:   http.MethodPost,
			id:       validID,
			ts:       tsStr,
			sigHdr:   webhooks.Sign(h.key, validID, ts, []byte(`{"commitment":`)),
			body:     []byte(`{"commitment":`),
			wantCode: http.StatusUnprocessableEntity,
		},
		{
			name:     "unknown JSON field",
			method:   http.MethodPost,
			id:       validID,
			ts:       tsStr,
			sigHdr:   webhooks.Sign(h.key, validID, ts, []byte(`{"commitment":"confirmed","extra":true,"event":{}}`)),
			body:     []byte(`{"commitment":"confirmed","extra":true,"event":{}}`),
			wantCode: http.StatusUnprocessableEntity,
		},
		{
			name:     "trailing JSON token",
			method:   http.MethodPost,
			id:       validID,
			ts:       tsStr,
			sigHdr:   webhooks.Sign(h.key, validID, ts, append(append([]byte{}, validBody...), []byte("{}")...)),
			body:     append(append([]byte{}, validBody...), []byte("{}")...),
			wantCode: http.StatusUnprocessableEntity,
		},
		{
			name:     "webhook id commitment suffix mismatch",
			method:   http.MethodPost,
			id:       makeWebhookID(sig, 0, CommitmentFinalized),
			ts:       tsStr,
			sigHdr:   webhooks.Sign(h.key, makeWebhookID(sig, 0, CommitmentFinalized), ts, validBody),
			body:     validBody,
			wantCode: http.StatusUnprocessableEntity,
		},
		{
			name:     "mainnet network rejected",
			method:   http.MethodPost,
			id:       validID,
			ts:       tsStr,
			sigHdr:   webhooks.Sign(h.key, validID, ts, bytes.Replace(validBody, []byte("solana-devnet"), []byte("solana-mainnet"), 1)),
			body:     bytes.Replace(validBody, []byte("solana-devnet"), []byte("solana-mainnet"), 1),
			wantCode: http.StatusUnprocessableEntity,
		},
		{
			name:     "float amount rejected",
			method:   http.MethodPost,
			id:       validID,
			ts:       tsStr,
			sigHdr:   webhooks.Sign(h.key, validID, ts, bytes.Replace(validBody, []byte(`"997500"`), []byte(`"997.50"`), 1)),
			body:     bytes.Replace(validBody, []byte(`"997500"`), []byte(`"997.50"`), 1),
			wantCode: http.StatusUnprocessableEntity,
		},
		{
			name:     "invalid base58 signature rejected",
			method:   http.MethodPost,
			id:       validID,
			ts:       tsStr,
			sigHdr:   webhooks.Sign(h.key, validID, ts, bytes.Replace(validBody, []byte(sig), []byte("bad-sig"), 1)),
			body:     bytes.Replace(validBody, []byte(sig), []byte("bad-sig"), 1),
			wantCode: http.StatusUnprocessableEntity,
		},
		{
			name:     "oversized body rejected",
			method:   http.MethodPost,
			id:       validID,
			ts:       tsStr,
			sigHdr:   validSig,
			body:     []byte(strings.Repeat("a", maxEventBody+1)),
			wantCode: http.StatusRequestEntityTooLarge,
		},
	}

	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			req := httptest.NewRequest(tc.method, "/internal/chain-events", bytes.NewReader(tc.body))
			if tc.id != "" {
				req.Header.Set("Webhook-Id", tc.id)
			}
			if tc.ts != "" {
				req.Header.Set("Webhook-Timestamp", tc.ts)
			}
			if tc.sigHdr != "" {
				req.Header.Add("Webhook-Signature", tc.sigHdr)
			}
			if tc.extraSig != "" {
				req.Header.Add("Webhook-Signature", tc.extraSig)
			}
			rec := httptest.NewRecorder()
			h.handler.ServeHTTP(rec, req)
			if rec.Code != tc.wantCode {
				t.Fatalf("got status %d, want %d", rec.Code, tc.wantCode)
			}
		})
	}

	if len(h.ledger.batches) != 0 || len(h.outbox) != 0 || len(h.breaks.breaks) != 0 {
		t.Fatalf("rejected deliveries mutated state: batches=%d outbox=%d breaks=%d",
			len(h.ledger.batches), len(h.outbox), len(h.breaks.breaks))
	}

	// Verify key-rotation multi-signature header succeeds when second signature matches.
	t.Run("key_rotation_second_signature_accepted", func(t *testing.T) {
		oldSig := webhooks.Sign(bytes.Repeat([]byte{0x11}, 32), validID, ts, validBody)
		req := httptest.NewRequest(http.MethodPost, "/internal/chain-events", bytes.NewReader(validBody))
		req.Header.Set("Webhook-Id", validID)
		req.Header.Set("Webhook-Timestamp", tsStr)
		req.Header.Set("Webhook-Signature", oldSig+" "+validSig)
		rec := httptest.NewRecorder()
		h.handler.ServeHTTP(rec, req)
		if rec.Code != http.StatusNoContent {
			t.Fatalf("key rotation delivery status = %d, want 204", rec.Code)
		}
	})
}
