package intents_test

import (
	"bytes"
	"context"
	"crypto/hmac"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"net/http/httptest"
	"os"
	"strconv"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/dakewamama/TSIX/services/payments-core/db/migrations"
	paymentsdb "github.com/dakewamama/TSIX/services/payments-core/internal/gen/sqlc"
	"github.com/dakewamama/TSIX/services/payments-core/internal/intents"
	"github.com/dakewamama/TSIX/services/payments-core/internal/ledger"
	"github.com/dakewamama/TSIX/services/payments-core/internal/webhooks"
	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgtype"
	"github.com/jackc/pgx/v5/pgxpool"
	"github.com/riverqueue/river"
	"github.com/riverqueue/river/riverdriver/riverpgxv5"
)

// RS-11 replay. Each subtest names the Reconciliation.tla action it drives and
// the invariant its final assertions check. Chain observations pass through
// the signed inbox and then through the version-checked intent transitions and
// the ledger in one PostgreSQL transaction, which is the model's atomic Observe.

const (
	replayMerchant    = "merchant-a"
	replayMode        = "test"
	replayMint        = "So11111111111111111111111111111111111111112"
	replayDestination = "9UMvu1QW8Hqb45LFCu1PRvEWNND84goAeiXTuakBpCWZ"
	replayAmount      = "1000000"
)

type replay struct {
	t     *testing.T
	pool  *pgxpool.Pool
	jobs  *river.Client[pgx.Tx]
	inbox http.Handler
	key   []byte
}

type observation struct {
	signature  string
	commitment string
	executedAt time.Time
}

func newReplay(t *testing.T) *replay {
	t.Helper()
	dsn := os.Getenv("PAYMENTS_MIGRATION_TEST_DATABASE_URL")
	if dsn == "" {
		t.Skip("requires PAYMENTS_MIGRATION_TEST_DATABASE_URL")
	}
	ctx, cancel := context.WithTimeout(context.Background(), time.Minute)
	defer cancel()
	admin, err := pgx.Connect(ctx, dsn)
	if err != nil {
		t.Fatal(err)
	}
	const name = "payments_reconciliation_replay_test"
	drop := func() {
		if _, err := admin.Exec(context.Background(), "DROP DATABASE IF EXISTS "+name+" WITH (FORCE)"); err != nil {
			t.Error(err)
		}
	}
	drop()
	if _, err := admin.Exec(ctx, "CREATE DATABASE "+name); err != nil {
		t.Fatal(err)
	}
	cfg, err := pgxpool.ParseConfig(dsn)
	if err != nil {
		t.Fatal(err)
	}
	cfg.ConnConfig.Database = name
	pool, err := pgxpool.NewWithConfig(ctx, cfg)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		pool.Close()
		drop()
		_ = admin.Close(context.Background())
	})
	if err := migrations.Up(ctx, pool); err != nil {
		t.Fatal(err)
	}
	jobs, err := river.NewClient(riverpgxv5.New(pool), &river.Config{})
	if err != nil {
		t.Fatal(err)
	}
	key := bytes.Repeat([]byte{0x5a}, 32)
	inbox, err := webhooks.OpenInbox(ctx, pool, "whsec_"+base64.StdEncoding.EncodeToString(key), false)
	if err != nil {
		t.Fatal(err)
	}
	return &replay{t: t, pool: pool, jobs: jobs, inbox: inbox, key: key}
}

func (r *replay) createIntent(idempotencyKey string) paymentsdb.PaymentsIntentsIntent {
	r.t.Helper()
	ctx := context.Background()
	tx, err := r.pool.Begin(ctx)
	if err != nil {
		r.t.Fatal(err)
	}
	defer tx.Rollback(ctx)
	created, err := intents.Create(ctx, tx, r.jobs,
		intents.Scope{MerchantID: replayMerchant, KeyMode: replayMode, IdempotencyKey: idempotencyKey},
		intents.Terms{Amount: replayAmount, Asset: replayMint, Network: "solana-devnet",
			Destination: replayDestination, ExpiresAt: time.Now().Add(time.Hour)})
	if err != nil {
		r.t.Fatal(err)
	}
	if err := tx.Commit(ctx); err != nil {
		r.t.Fatal(err)
	}
	return created
}

// deliver posts one signed chain-indexer delivery. The delivery ID is derived
// from the signature and commitment, as the indexer derives it.
func (r *replay) deliver(intent paymentsdb.PaymentsIntentsIntent, obs observation, note string) int {
	r.t.Helper()
	digest := sha256.Sum256([]byte(obs.signature))
	id := hex.EncodeToString(digest[:]) + "-" + obs.commitment
	body, err := json.Marshal(map[string]any{
		"commitment": obs.commitment,
		"event": map[string]any{
			"type": "payment_executed", "version": 1, "network": "solana-devnet",
			"signature": obs.signature, "intent_id": intent.IntentID.String(), "note": note,
		},
	})
	if err != nil {
		r.t.Fatal(err)
	}
	timestamp := strconv.FormatInt(time.Now().Unix(), 10)
	mac := hmac.New(sha256.New, r.key)
	mac.Write([]byte(id + "." + timestamp + "."))
	mac.Write(body)
	req := httptest.NewRequest(http.MethodPost, "/v1/chain-events", bytes.NewReader(body))
	req.Header.Set("Webhook-Id", id)
	req.Header.Set("Webhook-Timestamp", timestamp)
	req.Header.Set("Webhook-Signature", "v1,"+base64.StdEncoding.EncodeToString(mac.Sum(nil)))
	rec := httptest.NewRecorder()
	r.inbox.ServeHTTP(rec, req)
	return rec.Code
}

// apply is Observe(a, id): it records the evidence on the intent and, for
// finalized evidence, posts settlement in the same transaction. A refused
// transition leaves the intent and the ledger unchanged.
func (r *replay) apply(intent paymentsdb.PaymentsIntentsIntent, obs observation) (paymentsdb.PaymentsIntentsIntent, error) {
	ctx := context.Background()
	tx, err := r.pool.Begin(ctx)
	if err != nil {
		return paymentsdb.PaymentsIntentsIntent{}, err
	}
	defer tx.Rollback(ctx)
	queries := paymentsdb.New(tx)
	current, err := queries.GetStoredPaymentIntent(ctx, paymentsdb.GetStoredPaymentIntentParams{
		IntentID: intent.IntentID, MerchantID: intent.MerchantID, KeyMode: intent.KeyMode,
	})
	if err != nil {
		return paymentsdb.PaymentsIntentsIntent{}, err
	}
	sig := pgtype.Text{String: obs.signature, Valid: true}
	if obs.commitment == "confirmed" || current.Status == "requires_payment" {
		current, err = intents.RecordConfirmation(ctx, tx, paymentsdb.RecordPaymentConfirmationParams{
			IntentID: current.IntentID, MerchantID: current.MerchantID, KeyMode: current.KeyMode,
			ExpectedVersion: current.Version, Signature: sig,
			ExecutedAt: pgtype.Timestamptz{Time: obs.executedAt, Valid: true},
		})
		if err != nil {
			return paymentsdb.PaymentsIntentsIntent{}, fmt.Errorf("record confirmation: %w", err)
		}
	}
	if obs.commitment == "finalized" {
		current, err = queries.RecordPaymentFinality(ctx, paymentsdb.RecordPaymentFinalityParams{
			IntentID: current.IntentID, MerchantID: current.MerchantID, KeyMode: current.KeyMode,
			ExpectedVersion: current.Version, Signature: sig,
		})
		if err != nil {
			return paymentsdb.PaymentsIntentsIntent{}, fmt.Errorf("record finality: %w", err)
		}
		amount, err := intents.Amount(current)
		if err != nil {
			return paymentsdb.PaymentsIntentsIntent{}, err
		}
		if _, err := ledger.Post(ctx, tx, settlementReference(current), []ledger.Entry{
			{Account: "payer_clearing", Mint: current.Asset, Amount: "-" + amount},
			{Account: "merchant_available", Mint: current.Asset, Amount: amount},
		}); err != nil {
			return paymentsdb.PaymentsIntentsIntent{}, err
		}
	}
	return current, tx.Commit(ctx)
}

func settlementReference(intent paymentsdb.PaymentsIntentsIntent) ledger.Reference {
	return ledger.Reference{
		MerchantID: intent.MerchantID, Mode: intent.KeyMode,
		Value: "payment_intent:" + intent.IntentID.String() + ":settlement",
	}
}

// expectState asserts the literal end state: status, version, bound
// signature, and the number of ledger batches for the intent.
func (r *replay) expectState(intent paymentsdb.PaymentsIntentsIntent, status string, version int64, signature string, posts int) {
	r.t.Helper()
	ctx := context.Background()
	stored, err := paymentsdb.New(r.pool).GetStoredPaymentIntent(ctx, paymentsdb.GetStoredPaymentIntentParams{
		IntentID: intent.IntentID, MerchantID: intent.MerchantID, KeyMode: intent.KeyMode,
	})
	if err != nil {
		r.t.Fatal(err)
	}
	if stored.Status != status || stored.Version != version || stored.SettlementSignature.String != signature {
		r.t.Fatalf("intent = %s v%d sig %q, want %s v%d sig %q",
			stored.Status, stored.Version, stored.SettlementSignature.String, status, version, signature)
	}
	var count int
	if err := r.pool.QueryRow(ctx, `SELECT count(*) FROM payments_ledger.transactions
		WHERE merchant_id = $1 AND key_mode = $2 AND reference LIKE $3`,
		intent.MerchantID, intent.KeyMode, "payment_intent:"+intent.IntentID.String()+":%").Scan(&count); err != nil {
		r.t.Fatal(err)
	}
	if count != posts {
		r.t.Fatalf("ledger batches for intent = %d, want %d", count, posts)
	}
	if posts == 0 {
		return
	}
	var credited string
	if err := r.pool.QueryRow(ctx, `SELECT trunc(sum(e.amount))::text FROM payments_ledger.entries e
		JOIN payments_ledger.transactions t ON t.id = e.transaction_id
		WHERE t.reference = $1 AND e.account = 'merchant_available' AND e.mint = $2`,
		settlementReference(stored).Value, stored.Asset).Scan(&credited); err != nil {
		r.t.Fatal(err)
	}
	if credited != replayAmount {
		r.t.Fatalf("merchant credited %s base units, want %s", credited, replayAmount)
	}
}

func refused(t *testing.T, err error) {
	t.Helper()
	if !errors.Is(err, pgx.ErrNoRows) {
		t.Fatalf("expected the version-checked transition to refuse the observation, got %v", err)
	}
}

func signature(fill string) string { return strings.Repeat(fill, 88) }

func TestReconciliationReplay(t *testing.T) {
	r := newReplay(t)
	executed := time.Now()

	t.Run("same_signature_twice/Observe_AtMostOneSettlementPost", func(t *testing.T) {
		r.t = t
		intent := r.createIntent("rs11-duplicate")
		final := observation{signature("A"), "finalized", executed}
		if code := r.deliver(intent, final, ""); code != http.StatusNoContent {
			t.Fatalf("first delivery: %d", code)
		}
		if code := r.deliver(intent, final, ""); code != http.StatusNoContent {
			t.Fatalf("identical redelivery: %d, want 204", code)
		}
		if code := r.deliver(intent, final, "different envelope"); code != http.StatusConflict {
			t.Fatalf("same delivery ID with a different body: %d, want 409", code)
		}
		if _, err := r.apply(intent, final); err != nil {
			t.Fatal(err)
		}
		_, err := r.apply(intent, final)
		refused(t, err)
		r.expectState(intent, "succeeded", 3, final.signature, 1)

		other := r.createIntent("rs11-duplicate-other")
		_, err = r.apply(other, final)
		if !errors.Is(err, intents.ErrSignatureReused) {
			t.Fatalf("same signature on another intent: %v, want ErrSignatureReused", err)
		}
		r.expectState(other, "requires_payment", 1, "", 0)
	})

	t.Run("concurrent_duplicate/Observe_AtMostOneSettlementPost", func(t *testing.T) {
		r.t = t
		intent := r.createIntent("rs11-concurrent")
		final := observation{signature("C"), "finalized", executed}
		var wg sync.WaitGroup
		errs := make([]error, 4)
		for i := range errs {
			wg.Add(1)
			go func() {
				defer wg.Done()
				_, errs[i] = r.apply(intent, final)
			}()
		}
		wg.Wait()
		applied := 0
		for _, err := range errs {
			switch {
			case err == nil:
				applied++
			case errors.Is(err, pgx.ErrNoRows), errors.Is(err, intents.ErrSignatureReused):
			default:
				t.Fatalf("concurrent replay failed: %v", err)
			}
		}
		if applied != 1 {
			t.Fatalf("%d concurrent replays applied, want 1", applied)
		}
		r.expectState(intent, "succeeded", 3, final.signature, 1)
	})

	t.Run("two_signatures_one_intent/FailoverNeedsVerifiedFailure", func(t *testing.T) {
		r.t = t
		intent := r.createIntent("rs11-two-signatures")
		first := observation{signature("D"), "confirmed", executed}
		second := observation{signature("E"), "confirmed", executed}
		if _, err := r.apply(intent, first); err != nil {
			t.Fatal(err)
		}
		_, err := r.apply(intent, second)
		refused(t, err)
		second.commitment = "finalized"
		_, err = r.apply(intent, second)
		refused(t, err)
		r.expectState(intent, "processing", 2, first.signature, 0)
		first.commitment = "finalized"
		if _, err := r.apply(intent, first); err != nil {
			t.Fatal(err)
		}
		_, err = r.apply(intent, second)
		refused(t, err)
		r.expectState(intent, "succeeded", 3, first.signature, 1)
	})

	t.Run("confirmation_then_conflicting_finality/AmbiguityPersistsUntilObserved", func(t *testing.T) {
		r.t = t
		intent := r.createIntent("rs11-conflict")
		confirmed := observation{signature("F"), "confirmed", executed}
		conflicting := observation{signature("G"), "finalized", executed}
		if _, err := r.apply(intent, confirmed); err != nil {
			t.Fatal(err)
		}
		_, err := r.apply(intent, conflicting)
		refused(t, err)
		r.expectState(intent, "processing", 2, confirmed.signature, 0)
		confirmed.commitment = "finalized"
		if _, err := r.apply(intent, confirmed); err != nil {
			t.Fatal(err)
		}
		r.expectState(intent, "succeeded", 3, confirmed.signature, 1)
	})

	t.Run("observation_after_expiry/TerminalNeedsEvidence", func(t *testing.T) {
		r.t = t
		ctx := context.Background()
		intent := r.createIntent("rs11-expiry")
		if _, err := r.pool.Exec(ctx, `UPDATE payments_intents.intents
			SET created_at = now() - interval '2 hours', expires_at = now() - interval '1 hour' WHERE intent_id = $1`,
			intent.IntentID); err != nil {
			t.Fatal(err)
		}
		late := observation{signature("H"), "confirmed", time.Now()}
		_, err := r.apply(intent, late)
		refused(t, err)
		r.expectState(intent, "requires_payment", 1, "", 0)
		if _, err := paymentsdb.New(r.pool).ExpireStoredPaymentIntent(ctx, paymentsdb.ExpireStoredPaymentIntentParams{
			IntentID: intent.IntentID, MerchantID: intent.MerchantID, KeyMode: intent.KeyMode, ExpectedVersion: 1,
			VerifiedUnpaidThrough: pgtype.Timestamptz{Time: time.Now(), Valid: true},
		}); err != nil {
			t.Fatal(err)
		}
		inTime := observation{signature("J"), "finalized", time.Now().Add(-90 * time.Minute)}
		_, err = r.apply(intent, inTime)
		refused(t, err)
		r.expectState(intent, "expired", 2, "", 0)
	})

	t.Run("out_of_order_commitments/KnownOutcomeEventuallyObserved", func(t *testing.T) {
		r.t = t
		reversed := r.createIntent("rs11-reversed")
		final := observation{signature("K"), "finalized", executed}
		confirmed := observation{signature("K"), "confirmed", executed}
		processed := observation{signature("K"), "processed", executed}
		if _, err := r.apply(reversed, final); err != nil {
			t.Fatal(err)
		}
		_, err := r.apply(reversed, confirmed)
		refused(t, err)
		if code := r.deliver(reversed, processed, ""); code != http.StatusUnauthorized {
			t.Fatalf("processed delivery: %d, want 401 from the delivery ID check", code)
		}
		var stored int
		if err := r.pool.QueryRow(context.Background(), `SELECT count(*) FROM payments_webhooks.chain_event_inbox
			WHERE delivery_id LIKE '%-processed'`).Scan(&stored); err != nil || stored != 0 {
			t.Fatalf("inbox stored %d processed deliveries: %v", stored, err)
		}
		r.expectState(reversed, "succeeded", 3, final.signature, 1)

		forward := r.createIntent("rs11-forward")
		final.signature, confirmed.signature = signature("L"), signature("L")
		if _, err := r.apply(forward, confirmed); err != nil {
			t.Fatal(err)
		}
		r.expectState(forward, "processing", 2, confirmed.signature, 0)
		if _, err := r.apply(forward, final); err != nil {
			t.Fatal(err)
		}
		_, err = r.apply(forward, confirmed)
		refused(t, err)
		r.expectState(forward, "succeeded", 3, final.signature, 1)
	})

	t.Run("ledger_balances/SettlementMatchesFinalization", func(t *testing.T) {
		r.t = t
		var unbalanced, posts, succeeded int
		ctx := context.Background()
		if err := r.pool.QueryRow(ctx, `SELECT count(*) FROM (SELECT mint FROM payments_ledger.entries
			GROUP BY mint HAVING sum(amount) <> 0) m`).Scan(&unbalanced); err != nil || unbalanced != 0 {
			t.Fatalf("mints out of balance: %d, %v", unbalanced, err)
		}
		if err := r.pool.QueryRow(ctx, "SELECT count(*) FROM payments_ledger.transactions").Scan(&posts); err != nil {
			t.Fatal(err)
		}
		if err := r.pool.QueryRow(ctx, "SELECT count(*) FROM payments_intents.intents WHERE status = 'succeeded'").Scan(&succeeded); err != nil {
			t.Fatal(err)
		}
		if posts != succeeded || posts != 6 {
			t.Fatalf("ledger batches = %d, succeeded intents = %d, want 6 and 6", posts, succeeded)
		}
	})
}
