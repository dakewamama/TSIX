package migrations

import (
	"context"
	"errors"
	"math/big"
	"strings"
	"testing"
	"time"

	paymentsdb "github.com/dakewamama/TSIX/services/payments-core/internal/gen/sqlc"
	"github.com/dakewamama/TSIX/services/payments-core/internal/ledger"
	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgconn"
	"github.com/jackc/pgx/v5/pgtype"
	"github.com/jackc/pgx/v5/pgxpool"
)

func verifyStoredIntents(t *testing.T, ctx context.Context, pool *pgxpool.Pool) {
	t.Helper()
	queries := paymentsdb.New(pool)
	var id pgtype.UUID
	if err := id.Scan("019ce363-0000-7000-8000-000000000001"); err != nil {
		t.Fatal(err)
	}
	const maxUnits = ^uint64(0)
	args := paymentsdb.CreateStoredPaymentIntentParams{
		IntentID: id, MerchantID: "merchant-a", KeyMode: "test",
		Amount: pgtype.Numeric{Int: new(big.Int).SetUint64(maxUnits), Valid: true},
		Asset:  ledgerMint, Network: "solana-devnet", Destination: "9UMvu1QW8Hqb45LFCu1PRvEWNND84goAeiXTuakBpCWZ",
		IdempotencyKey: "intent-fixture", ExpiresAt: pgtype.Timestamptz{Time: time.Now().Add(time.Hour), Valid: true},
	}
	created, err := queries.CreateStoredPaymentIntent(ctx, args)
	if err != nil || created.Status != "requires_payment" || created.Version != 1 || created.Amount.Int.Cmp(args.Amount.Int) != 0 {
		t.Fatalf("created intent lost state or base units: %+v, %v", created, err)
	}
	assertAbsent := func(err error) {
		t.Helper()
		if !errors.Is(err, pgx.ErrNoRows) {
			t.Fatalf("expected the scope or transition guard to refuse the operation, got %v", err)
		}
	}
	key := paymentsdb.GetStoredPaymentIntentParams{IntentID: id, MerchantID: args.MerchantID, KeyMode: args.KeyMode}
	other := key
	other.MerchantID = "merchant-b"
	_, err = queries.GetStoredPaymentIntent(ctx, other)
	assertAbsent(err)
	other = key
	other.KeyMode = "live"
	_, err = queries.GetStoredPaymentIntent(ctx, other)
	assertAbsent(err)

	sig := pgtype.Text{String: strings.Repeat("A", 88), Valid: true}
	conf := paymentsdb.RecordPaymentConfirmationParams{
		IntentID: id, MerchantID: key.MerchantID, KeyMode: key.KeyMode, ExpectedVersion: 1, Signature: sig,
		ExecutedAt: pgtype.Timestamptz{Time: created.CreatedAt.Time.Add(time.Second), Valid: true},
	}
	final := paymentsdb.RecordPaymentFinalityParams{
		IntentID: id, MerchantID: key.MerchantID, KeyMode: key.KeyMode, ExpectedVersion: 1, Signature: sig,
	}
	_, err = queries.RecordPaymentFinality(ctx, final)
	assertAbsent(err)
	confirmationTx, err := pool.Begin(ctx)
	if err != nil {
		t.Fatal(err)
	}
	defer confirmationTx.Rollback(ctx)
	processing, err := queries.WithTx(confirmationTx).RecordPaymentConfirmation(ctx, conf)
	if err != nil || processing.Status != "processing" || processing.Version != 2 || processing.SettlementSignature != sig {
		t.Fatalf("confirmation did not bind the settlement signature: %+v, %v", processing, err)
	}
	units := args.Amount.Int.String()
	if _, err := ledger.Post(ctx, confirmationTx, ledger.Reference{
		MerchantID: key.MerchantID, Mode: key.KeyMode, Value: "intent-fixture:confirmed",
	}, []ledger.Entry{
		{Account: "payer_clearing", Mint: args.Asset, Amount: "-" + units},
		{Account: "merchant_pending", Mint: args.Asset, Amount: units},
	}); err != nil {
		t.Fatal(err)
	}
	if err := confirmationTx.Commit(ctx); err != nil {
		t.Fatal(err)
	}
	_, err = queries.RecordPaymentConfirmation(ctx, conf)
	assertAbsent(err)
	_, err = queries.RecordPaymentFinality(ctx, final)
	assertAbsent(err)
	final.ExpectedVersion = 2
	final.Signature.String = strings.Repeat("B", 88)
	_, err = queries.RecordPaymentFinality(ctx, final)
	assertAbsent(err)
	expire := paymentsdb.ExpireStoredPaymentIntentParams{
		IntentID: id, MerchantID: key.MerchantID, KeyMode: key.KeyMode, ExpectedVersion: 2,
		VerifiedUnpaidThrough: pgtype.Timestamptz{Time: time.Now(), Valid: true},
	}
	_, err = queries.ExpireStoredPaymentIntent(ctx, expire)
	assertAbsent(err)
	final.Signature = sig
	finalityTx, err := pool.Begin(ctx)
	if err != nil {
		t.Fatal(err)
	}
	defer finalityTx.Rollback(ctx)
	if _, err := queries.WithTx(finalityTx).RecordPaymentFinality(ctx, final); err != nil {
		t.Fatal(err)
	}
	if _, err := ledger.Post(ctx, finalityTx, ledger.Reference{
		MerchantID: key.MerchantID, Mode: key.KeyMode, Value: "intent-fixture:finalized",
	}, []ledger.Entry{
		{Account: "merchant_pending", Mint: args.Asset, Amount: "-" + units},
		{Account: "merchant_available", Mint: args.Asset, Amount: "1"},
	}); err != nil {
		t.Fatal(err)
	}
	var balanceErr *pgconn.PgError
	if err := finalityTx.Commit(ctx); !errors.As(err, &balanceErr) || balanceErr.Code != "23514" {
		t.Fatalf("expected deferred ledger constraint to reject finality: %v", err)
	}
	recovered, err := queries.GetStoredPaymentIntent(ctx, key)
	if err != nil || recovered.Status != "processing" || recovered.Version != 2 {
		t.Fatalf("rolled-back finality changed the stored intent: %+v, %v", recovered, err)
	}
	_, err = queries.GetLedgerTransaction(ctx, paymentsdb.GetLedgerTransactionParams{
		MerchantID: key.MerchantID, KeyMode: key.KeyMode, Reference: "intent-fixture:finalized",
	})
	assertAbsent(err)
	succeeded, err := queries.RecordPaymentFinality(ctx, final)
	if err != nil || succeeded.Status != "succeeded" || succeeded.Version != 3 {
		t.Fatalf("matching finality did not succeed: %+v, %v", succeeded, err)
	}
	_, err = queries.RecordPaymentFinality(ctx, final)
	assertAbsent(err)

	if err := args.IntentID.Scan("019ce363-0000-7000-8000-000000000002"); err != nil {
		t.Fatal(err)
	}
	var duplicate *pgconn.PgError
	if _, err := queries.CreateStoredPaymentIntent(ctx, args); !errors.As(err, &duplicate) || duplicate.ConstraintName != "intents_idempotency_key" {
		t.Fatalf("a second intent reused the idempotency key: %v", err)
	}
	args.IdempotencyKey = "intent-fixture-2"
	if _, err := queries.CreateStoredPaymentIntent(ctx, args); err != nil {
		t.Fatal(err)
	}
	expire.IntentID, expire.ExpectedVersion = args.IntentID, 1
	_, err = queries.ExpireStoredPaymentIntent(ctx, expire)
	assertAbsent(err)
	if _, err := pool.Exec(ctx, `UPDATE payments_intents.intents
		SET created_at = now() - interval '2 hours', expires_at = now() - interval '1 hour' WHERE intent_id = $1`,
		args.IntentID); err != nil {
		t.Fatal(err)
	}
	conf.IntentID = args.IntentID
	conf.ExecutedAt.Time = time.Now()
	_, err = queries.RecordPaymentConfirmation(ctx, conf)
	assertAbsent(err)
	expire.VerifiedUnpaidThrough.Time = time.Now().Add(-2 * time.Hour)
	_, err = queries.ExpireStoredPaymentIntent(ctx, expire)
	assertAbsent(err)
	expire.VerifiedUnpaidThrough.Time = time.Now()
	expired, err := queries.ExpireStoredPaymentIntent(ctx, expire)
	if err != nil || expired.Status != "expired" || expired.Version != 2 {
		t.Fatalf("elapsed unpaid intent did not expire: %+v, %v", expired, err)
	}
	conf.IntentID, conf.ExpectedVersion = args.IntentID, 2
	_, err = queries.RecordPaymentConfirmation(ctx, conf)
	assertAbsent(err)
}
