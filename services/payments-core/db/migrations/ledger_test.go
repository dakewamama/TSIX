package migrations

import (
	"context"
	"errors"
	"fmt"
	"strconv"
	"testing"
	"testing/quick"

	"github.com/dakewamama/TSIX/services/payments-core/internal/ledger"
	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgconn"
	"github.com/jackc/pgx/v5/pgxpool"
)

const ledgerMint = "7vCfh4uS6pr8G5GmoMJ7XXFAhk2KdebGtuJ17pEPSpJ3"
const ledgerOtherMint = "So11111111111111111111111111111111111111112"

func verifyLedger(t *testing.T, ctx context.Context, pool *pgxpool.Pool) {
	t.Helper()
	post := func(ref ledger.Reference, entries []ledger.Entry) (int64, error) {
		tx, err := pool.Begin(ctx)
		if err != nil {
			return 0, err
		}
		defer tx.Rollback(ctx)
		id, err := ledger.Post(ctx, tx, ref, entries)
		if err != nil {
			return 0, err
		}
		return id, tx.Commit(ctx)
	}
	entriesFor := func(amount string) []ledger.Entry {
		return []ledger.Entry{
			{Account: "payer_clearing", Mint: ledgerMint, Amount: "-" + amount},
			{Account: "merchant_pending", Mint: ledgerMint, Amount: amount},
		}
	}
	attempt := 0
	property := func(units uint64) bool {
		attempt++
		value := "1"
		if units != 0 {
			value = strconv.FormatUint(units, 10)
		}
		ref := ledger.Reference{MerchantID: "merchant-a", Mode: "test", Value: fmt.Sprintf("balanced-%d", attempt)}
		entries := entriesFor(value)
		if _, err := post(ref, entries); err != nil {
			t.Logf("balanced batch refused: %v", err)
			return false
		}
		ref.Value = fmt.Sprintf("cross-mint-%d", attempt)
		entries[1].Mint = ledgerOtherMint
		_, err := post(ref, entries)
		var dbErr *pgconn.PgError
		if !errors.As(err, &dbErr) || dbErr.Code != "23514" {
			t.Logf("globally balanced cross-mint batch returned %v", err)
			return false
		}
		return true
	}
	if err := quick.Check(property, &quick.Config{MaxCount: 16}); err != nil {
		t.Fatal(err)
	}
	ref := ledger.Reference{MerchantID: "merchant-a", Mode: "test", Value: "chain-event:confirmed"}
	const maxUnits = "18446744073709551615"
	id, err := post(ref, entriesFor(maxUnits))
	if err != nil {
		t.Fatal(err)
	}
	if replayed, err := post(ref, entriesFor(maxUnits)); err != nil || replayed != id {
		t.Fatalf("same reference did not replay: %d, %v", replayed, err)
	}
	if _, err := post(ref, entriesFor("1")); !errors.Is(err, ledger.ErrReferenceConflict) {
		t.Fatalf("conflicting reference returned %v", err)
	}
	other := ref
	other.Mode = "live"
	otherID, err := post(other, append(entriesFor("1"),
		ledger.Entry{Account: "payer_clearing", Mint: ledgerOtherMint, Amount: "-2"},
		ledger.Entry{Account: "merchant_pending", Mint: ledgerOtherMint, Amount: "2"},
	))
	if err != nil || otherID == id {
		t.Fatalf("balanced multi-mint batch did not use its own mode scope: %d, %v", otherID, err)
	}
	var debit, credit string
	if err := pool.QueryRow(ctx, `SELECT min(amount)::text, max(amount)::text
		FROM payments_ledger.entries WHERE transaction_id = $1`, id).Scan(&debit, &credit); err != nil || debit != "-"+maxUnits || credit != maxUnits {
		t.Fatalf("persisted base units changed: %s, %s, %v", debit, credit, err)
	}
	for _, statement := range []string{
		"UPDATE payments_ledger.entries SET amount = 1",
		"DELETE FROM payments_ledger.entries",
		"TRUNCATE payments_ledger.entries",
		"UPDATE payments_ledger.transactions SET reference = 'changed'",
		"DELETE FROM payments_ledger.transactions",
		"TRUNCATE payments_ledger.transactions, payments_ledger.entries",
	} {
		_, err := pool.Exec(ctx, statement)
		var dbErr *pgconn.PgError
		if !errors.As(err, &dbErr) || (dbErr.Code != "55000" && dbErr.Code != "42501") {
			t.Fatalf("mutation returned %v: %s", err, statement)
		}
	}
	_, err = pool.Exec(ctx, `INSERT INTO payments_ledger.entries (transaction_id, position, account, mint, amount)
		VALUES ($1, 2, 'merchant_pending', $2, 1)`, id, ledgerMint)
	var dbErr *pgconn.PgError
	if !errors.As(err, &dbErr) || dbErr.Code != "23514" {
		t.Fatalf("committed batch accepted a late entry: %v", err)
	}

	sealing, err := pool.Begin(ctx)
	if err != nil {
		t.Fatal(err)
	}
	defer sealing.Rollback(ctx)
	ref.Value = "same-transaction-seal"
	sealedID, err := ledger.Post(ctx, sealing, ref, entriesFor("1"))
	if err != nil {
		t.Fatal(err)
	}
	_, err = sealing.Exec(ctx, `INSERT INTO payments_ledger.entries (transaction_id, position, account, mint, amount)
		VALUES ($1, 2, 'payer_clearing', $2, -2), ($1, 3, 'merchant_pending', $2, 2)`, sealedID, ledgerMint)
	if !errors.As(err, &dbErr) || dbErr.Code != "23514" {
		t.Fatalf("sealed batch accepted more entries before commit: %v", err)
	}
	if err := sealing.Rollback(ctx); err != nil {
		t.Fatal(err)
	}

	fractional, err := pool.Begin(ctx)
	if err != nil {
		t.Fatal(err)
	}
	defer fractional.Rollback(ctx)
	var fractionalID int64
	if err := fractional.QueryRow(ctx, `INSERT INTO payments_ledger.transactions (merchant_id, key_mode, reference)
		VALUES ('merchant-a', 'test', 'fractional') RETURNING id`).Scan(&fractionalID); err != nil {
		t.Fatal(err)
	}
	_, err = fractional.Exec(ctx, `INSERT INTO payments_ledger.entries (transaction_id, position, account, mint, amount)
		VALUES ($1, 0, 'payer_clearing', $2, -1.5), ($1, 1, 'merchant_pending', $2, 1.5)`, fractionalID, ledgerMint)
	if !errors.As(err, &dbErr) || dbErr.Code != "23514" {
		t.Fatalf("fractional amounts were rounded or accepted: %v", err)
	}
	if err := fractional.Rollback(ctx); err != nil {
		t.Fatal(err)
	}

	tx, err := pool.Begin(ctx)
	if err != nil {
		t.Fatal(err)
	}
	defer tx.Rollback(ctx)
	ref.Value = "rollback"
	if _, err := ledger.Post(ctx, tx, ref, entriesFor("1")); err != nil {
		t.Fatal(err)
	}
	if err := tx.Rollback(ctx); err != nil {
		t.Fatal(err)
	}
	err = pool.QueryRow(ctx, "SELECT id FROM payments_ledger.transactions WHERE reference = 'rollback'").Scan(&id)
	if !errors.Is(err, pgx.ErrNoRows) {
		t.Fatalf("rolled back batch survived: %v", err)
	}
	verifyLedgerRuntimeRole(t, ctx, pool, entriesFor("1"))
}

func verifyLedgerRuntimeRole(t *testing.T, ctx context.Context, pool *pgxpool.Pool, entries []ledger.Entry) {
	t.Helper()
	tx, err := pool.Begin(ctx)
	if err != nil {
		t.Fatal(err)
	}
	defer tx.Rollback(ctx)
	_, err = tx.Exec(ctx, `
		CREATE ROLE payments_ledger_fixture_runtime NOLOGIN;
		GRANT USAGE ON SCHEMA payments_ledger TO payments_ledger_fixture_runtime;
		GRANT SELECT, INSERT ON payments_ledger.transactions, payments_ledger.entries TO payments_ledger_fixture_runtime;
		GRANT UPDATE (sealed) ON payments_ledger.transactions TO payments_ledger_fixture_runtime;
		GRANT USAGE ON SEQUENCE payments_ledger.transactions_id_seq TO payments_ledger_fixture_runtime;
		SET LOCAL ROLE payments_ledger_fixture_runtime;
	`)
	if err != nil {
		t.Fatal(err)
	}
	ref := ledger.Reference{MerchantID: "merchant-a", Mode: "test", Value: "restricted-runtime"}
	id, err := ledger.Post(ctx, tx, ref, entries)
	if err != nil {
		t.Fatalf("restricted runtime cannot post: %v", err)
	}
	if replay, err := ledger.Post(ctx, tx, ref, entries); err != nil || replay != id {
		t.Fatalf("restricted runtime cannot replay: %d, %v", replay, err)
	}
	if _, err := tx.Exec(ctx, "SET CONSTRAINTS ALL IMMEDIATE"); err != nil {
		t.Fatalf("restricted runtime cannot validate the sealed batch: %v", err)
	}
	for _, statement := range []string{
		"UPDATE payments_ledger.entries SET amount = 1",
		"DELETE FROM payments_ledger.entries",
		"TRUNCATE payments_ledger.entries",
		"ALTER TABLE payments_ledger.entries DISABLE TRIGGER USER",
	} {
		attempt, err := tx.Begin(ctx)
		if err != nil {
			t.Fatal(err)
		}
		_, writeErr := attempt.Exec(ctx, statement)
		if err := attempt.Rollback(ctx); err != nil {
			t.Fatal(err)
		}
		var dbErr *pgconn.PgError
		if !errors.As(writeErr, &dbErr) || dbErr.Code != "42501" {
			t.Fatalf("restricted runtime mutation returned %v: %s", writeErr, statement)
		}
	}
}
