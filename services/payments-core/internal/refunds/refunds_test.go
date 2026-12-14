package refunds

import (
	"context"
	"crypto/ed25519"
	"crypto/rand"
	"errors"
	"math"
	"sync/atomic"
	"testing"
	"time"

	"github.com/dakewamama/TSIX/services/payments-core/internal/intents"
	"github.com/dakewamama/TSIX/services/payments-core/internal/ledger"
	"github.com/dakewamama/TSIX/services/payments-core/internal/signer"
)

const (
	testMerchantID  = "merch_123"
	testKeyMode     = "test"
	testIntentID    = "pi_001"
	testMint        = "EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v"
	testNetwork     = "solana-devnet"
	testPayerWallet = "9xQeWvG816bUx9EPjHmaT23yvVM2ZWbrrpZb9PusVFin"
)

type stubTxBuilder struct {
	build func(ctx context.Context, r Refund) ([]byte, error)
}

func (b stubTxBuilder) BuildRefundTransaction(ctx context.Context, r Refund) ([]byte, error) {
	if b.build != nil {
		return b.build(ctx, r)
	}
	return []byte("unsigned-refund-tx:" + r.ID), nil
}

type stubSigner struct {
	calls atomic.Int64
	pub   [32]byte
	sign  func(ctx context.Context, tx []byte) (signer.SignedTransaction, error)
}

func (s *stubSigner) SignTransaction(ctx context.Context, tx []byte) (signer.SignedTransaction, error) {
	s.calls.Add(1)
	if s.sign != nil {
		return s.sign(ctx, tx)
	}
	var sig [64]byte
	sig[0] = 0xab
	return signer.SignedTransaction{
		Raw:             append([]byte("signed:"), tx...),
		Signature:       sig,
		SignatureBase58: "5eykt4UsFv8P8NJdTREpY1vzqKqZKvdpKuc147dw2N9d",
		ActivityID:      "act_123",
	}, nil
}

func (s *stubSigner) PublicKey() [32]byte { return s.pub }

type stubSubmitter struct {
	calls  atomic.Int64
	submit func(ctx context.Context, r Refund, signed signer.SignedTransaction) (SubmitResult, error)
}

func (s *stubSubmitter) Submit(ctx context.Context, r Refund, signed signer.SignedTransaction) (SubmitResult, error) {
	s.calls.Add(1)
	if s.submit != nil {
		return s.submit(ctx, r, signed)
	}
	return SubmitResult{Signature: signed.SignatureBase58, Finalized: true}, nil
}

func newTestFixture(t *testing.T, intentAmount uint64, intentStatus string) (*Service, *MemoryStore, *MemoryLedger, *stubSigner, *stubSubmitter) {
	t.Helper()
	store := NewMemoryStore()
	store.PutIntent(PaymentIntent{
		ID:          testIntentID,
		MerchantID:  testMerchantID,
		KeyMode:     testKeyMode,
		Status:      intentStatus,
		Amount:      intentAmount,
		Mint:        testMint,
		Network:     testNetwork,
		PayerWallet: testPayerWallet,
	})
	led := NewMemoryLedger()
	sig := &stubSigner{}
	sub := &stubSubmitter{}
	now := time.Date(2026, 4, 1, 12, 0, 0, 0, time.UTC)

	svc, err := NewService(Config{
		Intents:   store,
		Store:     store,
		Post:      led.Post,
		TxBuilder: stubTxBuilder{},
		Signer:    sig,
		Submitter: sub,
		Now:       func() time.Time { return now },
	})
	if err != nil {
		t.Fatalf("NewService: %v", err)
	}
	return svc, store, led, sig, sub
}

func assertAllBatchesZeroSum(t *testing.T, led *MemoryLedger, mint string) {
	t.Helper()
	for _, b := range led.Batches() {
		if err := ValidateBalanced(b.Entries); err != nil {
			t.Fatalf("batch %d (%s) unbalanced: %v", b.ID, b.Ref.Value, err)
		}
	}
	if sum := led.MintNetSum(mint); sum.Sign() != 0 {
		t.Fatalf("expected global ledger sum for mint %s to be 0, got %s", mint, sum.String())
	}
}

func TestFullRefundAndSignaturePersistedBeforeBroadcast(t *testing.T) {
	svc, store, led, _, sub := newTestFixture(t, 1_000_000, intents.StatusSucceeded)

	var persistedSigBeforeSubmit string
	sub.submit = func(ctx context.Context, r Refund, signed signer.SignedTransaction) (SubmitResult, error) {
		stored, err := store.GetByID(ctx, r.ID)
		if err != nil {
			t.Fatalf("GetByID inside Submit: %v", err)
		}
		persistedSigBeforeSubmit = stored.Signature
		return SubmitResult{Signature: signed.SignatureBase58, Finalized: true}, nil
	}

	got, err := svc.Process(context.Background(), CreateRequest{
		MerchantID:     testMerchantID,
		KeyMode:        testKeyMode,
		IntentID:       testIntentID,
		IdempotencyKey: "ref-full-1",
		Amount:         1_000_000,
		Reason:         "customer_request",
	})
	if err != nil {
		t.Fatalf("Process full refund: %v", err)
	}
	if got.Status != StatusSucceeded {
		t.Fatalf("expected status %q, got %q", StatusSucceeded, got.Status)
	}
	if got.Destination != testPayerWallet {
		t.Fatalf("expected default destination %q, got %q", testPayerWallet, got.Destination)
	}
	if persistedSigBeforeSubmit == "" || persistedSigBeforeSubmit != got.Signature {
		t.Fatalf("signature was not persisted before broadcast: got %q, want %q", persistedSigBeforeSubmit, got.Signature)
	}

	batches := led.Batches()
	if len(batches) != 2 {
		t.Fatalf("expected 2 ledger batches (initiated + finalized), got %d", len(batches))
	}
	assertAllBatchesZeroSum(t, led, testMint)

	if b := led.Balance(AccountMerchantAvailable, testMint).Int64(); b != -1_000_000 {
		t.Fatalf("merchant_available = %d, want -1000000", b)
	}
	if b := led.Balance(AccountRefundClearing, testMint).Int64(); b != 0 {
		t.Fatalf("refund_clearing = %d, want 0", b)
	}
	if b := led.Balance(AccountPayerClearing, testMint).Int64(); b != 1_000_000 {
		t.Fatalf("payer_clearing = %d, want 1000000", b)
	}
}

func TestMultiplePartialRefundsUpToExactCap(t *testing.T) {
	svc, _, led, _, _ := newTestFixture(t, 1_000, intents.StatusSucceeded)
	ctx := context.Background()

	parts := []struct {
		key    string
		amount uint64
	}{
		{"part-1", 300},
		{"part-2", 400},
		{"part-3", 300},
	}

	for _, p := range parts {
		r, err := svc.Process(ctx, CreateRequest{
			MerchantID:     testMerchantID,
			KeyMode:        testKeyMode,
			IntentID:       testIntentID,
			IdempotencyKey: p.key,
			Amount:         p.amount,
		})
		if err != nil {
			t.Fatalf("partial refund %s (%d): %v", p.key, p.amount, err)
		}
		if r.Status != StatusSucceeded {
			t.Fatalf("partial refund %s status = %q, want %q", p.key, r.Status, StatusSucceeded)
		}
	}

	list, err := svc.ListByIntent(ctx, testMerchantID, testKeyMode, testIntentID)
	if err != nil {
		t.Fatalf("ListByIntent: %v", err)
	}
	if len(list) != 3 {
		t.Fatalf("expected 3 partial refunds, got %d", len(list))
	}

	// Any further positive refund must be refused with ErrExceedsRefundable.
	_, err = svc.Process(ctx, CreateRequest{
		MerchantID:     testMerchantID,
		KeyMode:        testKeyMode,
		IntentID:       testIntentID,
		IdempotencyKey: "part-4-over",
		Amount:         1,
	})
	if !errors.Is(err, ErrExceedsRefundable) {
		t.Fatalf("expected ErrExceedsRefundable after hitting cap, got %v", err)
	}

	assertAllBatchesZeroSum(t, led, testMint)
	if b := led.Balance(AccountMerchantAvailable, testMint).Int64(); b != -1_000 {
		t.Fatalf("merchant_available = %d, want -1000", b)
	}
	if b := led.Balance(AccountRefundClearing, testMint).Int64(); b != 0 {
		t.Fatalf("refund_clearing = %d, want 0", b)
	}
	if b := led.Balance(AccountPayerClearing, testMint).Int64(); b != 1_000 {
		t.Fatalf("payer_clearing = %d, want 1000", b)
	}
}

func TestOverRefundAndInvalidAmountRefused(t *testing.T) {
	svc, _, led, _, _ := newTestFixture(t, 500, intents.StatusSucceeded)
	ctx := context.Background()

	if _, err := svc.Initiate(ctx, CreateRequest{
		MerchantID:     testMerchantID,
		KeyMode:        testKeyMode,
		IntentID:       testIntentID,
		IdempotencyKey: "zero-amt",
		Amount:         0,
	}); !errors.Is(err, ErrInvalidAmount) {
		t.Fatalf("zero amount: got %v, want ErrInvalidAmount", err)
	}

	if _, err := svc.Initiate(ctx, CreateRequest{
		MerchantID:     testMerchantID,
		KeyMode:        testKeyMode,
		IntentID:       testIntentID,
		IdempotencyKey: "over-single",
		Amount:         501,
	}); !errors.Is(err, ErrExceedsRefundable) {
		t.Fatalf("over-single: got %v, want ErrExceedsRefundable", err)
	}

	if _, err := svc.Initiate(ctx, CreateRequest{
		MerchantID:     testMerchantID,
		KeyMode:        testKeyMode,
		IntentID:       testIntentID,
		IdempotencyKey: "overflow-max",
		Amount:         math.MaxUint64,
	}); !errors.Is(err, ErrExceedsRefundable) {
		t.Fatalf("overflow-max: got %v, want ErrExceedsRefundable", err)
	}

	if len(led.Batches()) != 0 {
		t.Fatalf("expected 0 ledger batches after refused refunds, got %d", len(led.Batches()))
	}
}

func TestNonSucceededIntentRefused(t *testing.T) {
	disallowed := []string{
		intents.StatusRequiresPayment,
		intents.StatusProcessing,
		intents.StatusRequiresAction,
		intents.StatusExpired,
		intents.StatusCanceled,
		intents.StatusFailed,
		intents.StatusRefundPending,
		intents.StatusRefunded,
	}

	for _, status := range disallowed {
		t.Run(status, func(t *testing.T) {
			svc, _, led, sig, sub := newTestFixture(t, 1_000, status)
			_, err := svc.Process(context.Background(), CreateRequest{
				MerchantID:     testMerchantID,
				KeyMode:        testKeyMode,
				IntentID:       testIntentID,
				IdempotencyKey: "ref-" + status,
				Amount:         500,
			})
			if !errors.Is(err, ErrIntentNotRefundable) {
				t.Fatalf("status %q: got %v, want ErrIntentNotRefundable", status, err)
			}
			if len(led.Batches()) != 0 {
				t.Fatalf("status %q: expected 0 ledger batches, got %d", status, len(led.Batches()))
			}
			if sig.calls.Load() != 0 || sub.calls.Load() != 0 {
				t.Fatalf("status %q: signer/submitter should not be called", status)
			}
		})
	}
}

func TestIdempotencyReplayAndConflict(t *testing.T) {
	svc, store, led, sig, sub := newTestFixture(t, 1_000, intents.StatusSucceeded)
	ctx := context.Background()

	// Missing idempotency key is rejected.
	if _, err := svc.Initiate(ctx, CreateRequest{
		MerchantID: testMerchantID,
		KeyMode:    testKeyMode,
		IntentID:   testIntentID,
		Amount:     250,
	}); !errors.Is(err, ErrIdempotencyRequired) {
		t.Fatalf("missing key: got %v, want ErrIdempotencyRequired", err)
	}

	req := CreateRequest{
		MerchantID:     testMerchantID,
		KeyMode:        testKeyMode,
		IntentID:       testIntentID,
		IdempotencyKey: "idem-1",
		Amount:         1_000,
		Reason:         "duplicate_charge",
	}
	first, err := svc.Process(ctx, req)
	if err != nil {
		t.Fatalf("first Process: %v", err)
	}

	// Identical replay returns existing refund without re-posting or re-signing,
	// even though 100% of the intent is already refunded.
	replay, err := svc.Process(ctx, req)
	if err != nil {
		t.Fatalf("replay Process: %v", err)
	}
	if replay.ID != first.ID || replay.Status != StatusSucceeded {
		t.Fatalf("replay mismatch: got %+v, want ID %s succeeded", replay, first.ID)
	}
	if sig.calls.Load() != 1 || sub.calls.Load() != 1 {
		t.Fatalf("expected 1 signer and 1 submitter call across replay, got %d and %d", sig.calls.Load(), sub.calls.Load())
	}
	if len(led.Batches()) != 2 {
		t.Fatalf("expected 2 ledger batches across replay, got %d", len(led.Batches()))
	}

	// Same key with different amount -> ErrIdempotencyConflict.
	conflictAmt := req
	conflictAmt.Amount = 500
	if _, err := svc.Process(ctx, conflictAmt); !errors.Is(err, ErrIdempotencyConflict) {
		t.Fatalf("conflict amount: got %v, want ErrIdempotencyConflict", err)
	}

	// Same key with different destination -> ErrIdempotencyConflict.
	conflictDest := req
	conflictDest.Destination = "DifferentWallet1111111111111111111111111111"
	if _, err := svc.Process(ctx, conflictDest); !errors.Is(err, ErrIdempotencyConflict) {
		t.Fatalf("conflict destination: got %v, want ErrIdempotencyConflict", err)
	}

	// Same key with different reason -> ErrIdempotencyConflict.
	conflictReason := req
	conflictReason.Reason = "other_reason"
	if _, err := svc.Process(ctx, conflictReason); !errors.Is(err, ErrIdempotencyConflict) {
		t.Fatalf("conflict reason: got %v, want ErrIdempotencyConflict", err)
	}

	// Same idempotency key in another key mode is isolated.
	store.PutIntent(PaymentIntent{
		ID:          testIntentID,
		MerchantID:  testMerchantID,
		KeyMode:     "live",
		Status:      intents.StatusSucceeded,
		Amount:      1_000,
		Mint:        testMint,
		Network:     testNetwork,
		PayerWallet: testPayerWallet,
	})
	liveReq := req
	liveReq.KeyMode = "live"
	liveRefund, err := svc.Process(ctx, liveReq)
	if err != nil {
		t.Fatalf("live mode same key: %v", err)
	}
	if liveRefund.ID == first.ID {
		t.Fatalf("expected distinct refund ID across key modes")
	}
}

func TestVerifiedTerminalFailurePostsReversalAndFreesCapacity(t *testing.T) {
	cases := []struct {
		name         string
		signerErr    error
		submitterErr error
		wantErr      error
	}{
		{
			name:      "signer_policy_rejected",
			signerErr: signer.ErrRejected,
			wantErr:   signer.ErrRejected,
		},
		{
			name:         "submitter_preflight_rejected",
			submitterErr: ErrSubmitRejected,
			wantErr:      ErrSubmitRejected,
		},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			svc, _, led, sig, sub := newTestFixture(t, 1_000, intents.StatusSucceeded)
			ctx := context.Background()

			if tc.signerErr != nil {
				sig.sign = func(context.Context, []byte) (signer.SignedTransaction, error) {
					return signer.SignedTransaction{}, tc.signerErr
				}
			}
			if tc.submitterErr != nil {
				sub.submit = func(context.Context, Refund, signer.SignedTransaction) (SubmitResult, error) {
					return SubmitResult{}, tc.submitterErr
				}
			}

			r, err := svc.Process(ctx, CreateRequest{
				MerchantID:     testMerchantID,
				KeyMode:        testKeyMode,
				IntentID:       testIntentID,
				IdempotencyKey: "fail-1",
				Amount:         1_000,
			})
			if !errors.Is(err, tc.wantErr) {
				t.Fatalf("got err %v, want %v", err, tc.wantErr)
			}
			if r.Status != StatusFailed {
				t.Fatalf("expected status %q, got %q", StatusFailed, r.Status)
			}

			// Append-only: initiation batch + reversing batch both exist.
			batches := led.Batches()
			if len(batches) != 2 {
				t.Fatalf("expected 2 append-only batches (initiated + failed reversal), got %d", len(batches))
			}
			assertAllBatchesZeroSum(t, led, testMint)
			if b := led.Balance(AccountMerchantAvailable, testMint).Int64(); b != 0 {
				t.Fatalf("merchant_available after reversal = %d, want 0", b)
			}
			if b := led.Balance(AccountRefundClearing, testMint).Int64(); b != 0 {
				t.Fatalf("refund_clearing after reversal = %d, want 0", b)
			}

			// Because the first refund terminally failed, full capacity is available
			// for a fresh refund with a new idempotency key.
			sig.sign = nil
			sub.submit = nil
			r2, err := svc.Process(ctx, CreateRequest{
				MerchantID:     testMerchantID,
				KeyMode:        testKeyMode,
				IntentID:       testIntentID,
				IdempotencyKey: "retry-fresh-key",
				Amount:         1_000,
			})
			if err != nil {
				t.Fatalf("fresh refund after verified failure: %v", err)
			}
			if r2.Status != StatusSucceeded {
				t.Fatalf("expected status %q, got %q", StatusSucceeded, r2.Status)
			}
			assertAllBatchesZeroSum(t, led, testMint)
		})
	}
}

func TestSignerTimeoutBecomesUnresolvedAndBlocksDuplicatePayoutOnRetry(t *testing.T) {
	for _, tc := range []struct {
		name string
		err  error
	}{
		{"deadline_exceeded", context.DeadlineExceeded},
		{"signer_unresolved", signer.ErrUnresolved},
	} {
		t.Run(tc.name, func(t *testing.T) {
			svc, _, led, sig, sub := newTestFixture(t, 1_000, intents.StatusSucceeded)
			ctx := context.Background()

			sig.sign = func(context.Context, []byte) (signer.SignedTransaction, error) {
				return signer.SignedTransaction{}, tc.err
			}

			req := CreateRequest{
				MerchantID:     testMerchantID,
				KeyMode:        testKeyMode,
				IntentID:       testIntentID,
				IdempotencyKey: "timeout-signer-1",
				Amount:         1_000,
			}
			r, err := svc.Process(ctx, req)
			if !errors.Is(err, ErrUnresolved) {
				t.Fatalf("expected ErrUnresolved, got %v", err)
			}
			if r.Status != StatusUnresolved {
				t.Fatalf("expected status %q (never failed), got %q", StatusUnresolved, r.Status)
			}
			if sub.calls.Load() != 0 {
				t.Fatalf("submitter must not be called when signer timed out")
			}

			// Only initiation batch exists; funds stay held in refund_clearing.
			if len(led.Batches()) != 1 {
				t.Fatalf("expected 1 ledger batch (initiated only), got %d", len(led.Batches()))
			}
			assertAllBatchesZeroSum(t, led, testMint)
			if b := led.Balance(AccountRefundClearing, testMint).Int64(); b != 1_000 {
				t.Fatalf("refund_clearing = %d, want 1000", b)
			}

			// Even if the signer recovers, retrying Execute or Process MUST be blocked
			// and MUST NOT call signer or submitter a second time.
			sig.sign = nil
			if _, err := svc.Execute(ctx, r.ID); !errors.Is(err, ErrUnresolved) {
				t.Fatalf("Execute retry on unresolved: got %v, want ErrUnresolved", err)
			}
			if _, err := svc.Process(ctx, req); !errors.Is(err, ErrUnresolved) {
				t.Fatalf("Process retry on unresolved: got %v, want ErrUnresolved", err)
			}
			if sig.calls.Load() != 1 {
				t.Fatalf("signer called %d times; retry must not re-sign", sig.calls.Load())
			}
			if sub.calls.Load() != 0 {
				t.Fatalf("submitter called %d times; retry must not submit", sub.calls.Load())
			}

			// A new idempotency key for the same intent is also blocked because
			// unresolved funds remain reserved against intent capacity.
			if _, err := svc.Process(ctx, CreateRequest{
				MerchantID:     testMerchantID,
				KeyMode:        testKeyMode,
				IntentID:       testIntentID,
				IdempotencyKey: "timeout-signer-new-key",
				Amount:         1_000,
			}); !errors.Is(err, ErrExceedsRefundable) {
				t.Fatalf("new key while unresolved: got %v, want ErrExceedsRefundable", err)
			}
		})
	}
}

func TestSubmitterTimeoutBecomesUnresolvedAndReconciles(t *testing.T) {
	t.Run("reconcile_to_finalized", func(t *testing.T) {
		svc, _, led, sig, sub := newTestFixture(t, 1_000, intents.StatusSucceeded)
		ctx := context.Background()

		sub.submit = func(context.Context, Refund, signer.SignedTransaction) (SubmitResult, error) {
			return SubmitResult{}, context.DeadlineExceeded
		}

		req := CreateRequest{
			MerchantID:     testMerchantID,
			KeyMode:        testKeyMode,
			IntentID:       testIntentID,
			IdempotencyKey: "timeout-submit-1",
			Amount:         1_000,
		}
		r, err := svc.Process(ctx, req)
		if !errors.Is(err, ErrUnresolved) {
			t.Fatalf("expected ErrUnresolved, got %v", err)
		}
		if r.Status != StatusUnresolved {
			t.Fatalf("expected status %q, got %q", StatusUnresolved, r.Status)
		}
		if r.Signature == "" {
			t.Fatalf("expected signature persisted before broadcast to remain on unresolved refund")
		}

		// Retry must be blocked without calling signer or submitter again.
		sub.submit = nil
		if _, err := svc.Process(ctx, req); !errors.Is(err, ErrUnresolved) {
			t.Fatalf("retry on unresolved submit: got %v, want ErrUnresolved", err)
		}
		if sig.calls.Load() != 1 || sub.calls.Load() != 1 {
			t.Fatalf("expected 1 signer and 1 submitter call, got %d and %d", sig.calls.Load(), sub.calls.Load())
		}

		// Reconciliation confirms transaction finalized on-chain.
		finalized, err := svc.RecordFinality(ctx, r.ID, r.Signature)
		if err != nil {
			t.Fatalf("RecordFinality: %v", err)
		}
		if finalized.Status != StatusSucceeded {
			t.Fatalf("expected status %q, got %q", StatusSucceeded, finalized.Status)
		}
		assertAllBatchesZeroSum(t, led, testMint)
		if b := led.Balance(AccountPayerClearing, testMint).Int64(); b != 1_000 {
			t.Fatalf("payer_clearing = %d, want 1000", b)
		}
		if b := led.Balance(AccountRefundClearing, testMint).Int64(); b != 0 {
			t.Fatalf("refund_clearing = %d, want 0", b)
		}
	})

	t.Run("reconcile_to_failed_posts_reversal", func(t *testing.T) {
		svc, _, led, _, sub := newTestFixture(t, 1_000, intents.StatusSucceeded)
		ctx := context.Background()

		sub.submit = func(context.Context, Refund, signer.SignedTransaction) (SubmitResult, error) {
			return SubmitResult{}, context.DeadlineExceeded
		}

		r, err := svc.Process(ctx, CreateRequest{
			MerchantID:     testMerchantID,
			KeyMode:        testKeyMode,
			IntentID:       testIntentID,
			IdempotencyKey: "timeout-submit-2",
			Amount:         1_000,
		})
		if !errors.Is(err, ErrUnresolved) {
			t.Fatalf("expected ErrUnresolved, got %v", err)
		}

		failed, err := svc.RecordFailure(ctx, r.ID, "blockhash_expired_unlanded")
		if err != nil {
			t.Fatalf("RecordFailure: %v", err)
		}
		if failed.Status != StatusFailed {
			t.Fatalf("expected status %q, got %q", StatusFailed, failed.Status)
		}
		assertAllBatchesZeroSum(t, led, testMint)
		if b := led.Balance(AccountMerchantAvailable, testMint).Int64(); b != 0 {
			t.Fatalf("merchant_available = %d, want 0", b)
		}
		if b := led.Balance(AccountRefundClearing, testMint).Int64(); b != 0 {
			t.Fatalf("refund_clearing = %d, want 0", b)
		}
	})
}

func TestValidateBalancedRejectsInvalidBatches(t *testing.T) {
	cases := []struct {
		name    string
		entries []ledger.Entry
	}{
		{"empty", nil},
		{"unbalanced", []ledger.Entry{
			{Account: AccountMerchantAvailable, Mint: testMint, Amount: "-100"},
			{Account: AccountRefundClearing, Mint: testMint, Amount: "99"},
		}},
		{"zero_amount", []ledger.Entry{
			{Account: AccountMerchantAvailable, Mint: testMint, Amount: "0"},
		}},
		{"missing_mint", []ledger.Entry{
			{Account: AccountMerchantAvailable, Mint: "", Amount: "-100"},
			{Account: AccountRefundClearing, Mint: "", Amount: "100"},
		}},
		{"missing_account", []ledger.Entry{
			{Account: "", Mint: testMint, Amount: "-100"},
			{Account: AccountRefundClearing, Mint: testMint, Amount: "100"},
		}},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			if err := ValidateBalanced(tc.entries); !errors.Is(err, ErrUnbalancedLedger) {
				t.Fatalf("got %v, want ErrUnbalancedLedger", err)
			}
		})
	}
}

func TestLocalKeypairSignerIntegration(t *testing.T) {
	pub, priv, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatalf("GenerateKey: %v", err)
	}
	localSigner, err := signer.NewLocalKeypairSigner(signer.LocalConfig{
		Network:    "devnet",
		PrivateKey: priv,
	})
	if err != nil {
		t.Fatalf("NewLocalKeypairSigner: %v", err)
	}

	store := NewMemoryStore()
	store.PutIntent(PaymentIntent{
		ID:          testIntentID,
		MerchantID:  testMerchantID,
		KeyMode:     testKeyMode,
		Status:      intents.StatusSucceeded,
		Amount:      250_000,
		Mint:        testMint,
		Network:     testNetwork,
		PayerWallet: testPayerWallet,
	})
	led := NewMemoryLedger()

	// Minimal valid Solana legacy wire transaction requiring localSigner's pubkey.
	buildMinimalTx := func(_ context.Context, _ Refund) ([]byte, error) {
		tx := make([]byte, 0, 1+64+3+1+32+32+1)
		tx = append(tx, 1)                // compact-u16: 1 signature
		tx = append(tx, make([]byte, 64)...) // empty signature slot
		tx = append(tx, 1, 0, 0)          // header: 1 required sig, 0 ro signed, 0 ro unsigned
		tx = append(tx, 1)                // compact-u16: 1 account key
		tx = append(tx, pub...)           // signer public key
		tx = append(tx, make([]byte, 32)...) // recent blockhash
		tx = append(tx, 0)                // compact-u16: 0 instructions
		return tx, nil
	}

	svc, err := NewService(Config{
		Intents:   store,
		Store:     store,
		Post:      led.Post,
		TxBuilder: stubTxBuilder{build: buildMinimalTx},
		Signer:    localSigner,
		Submitter: &stubSubmitter{},
	})
	if err != nil {
		t.Fatalf("NewService: %v", err)
	}

	got, err := svc.Process(context.Background(), CreateRequest{
		MerchantID:     testMerchantID,
		KeyMode:        testKeyMode,
		IntentID:       testIntentID,
		IdempotencyKey: "local-signer-1",
		Amount:         250_000,
	})
	if err != nil {
		t.Fatalf("Process with LocalKeypairSigner: %v", err)
	}
	if got.Status != StatusSucceeded {
		t.Fatalf("expected status %q, got %q", StatusSucceeded, got.Status)
	}
	if got.Signature == "" {
		t.Fatalf("expected non-empty base58 signature from LocalKeypairSigner")
	}
	assertAllBatchesZeroSum(t, led, testMint)
}
