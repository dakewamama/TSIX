package migrations

import (
	"context"
	"errors"
	"fmt"
	"math"
	"math/big"
	"math/rand/v2"
	"os"
	"slices"
	"strconv"
	"testing"
	"time"

	"github.com/dakewamama/TSIX/services/payments-core/internal/ledger"
	"github.com/jackc/pgx/v5/pgconn"
	"github.com/jackc/pgx/v5/pgxpool"
)

const ledgerPropertyBatches = 400

type ledgerBatchKind int

const (
	ledgerBalanced ledgerBatchKind = iota
	ledgerCrossMint
	ledgerSingleEntry
	ledgerZeroAmount
	ledgerOffByOne
	ledgerBatchKinds
)

var ledgerMints = [2]string{ledgerMint, ledgerOtherMint}

func ledgerPropertySeed(t *testing.T) uint64 {
	t.Helper()
	value := os.Getenv("PAYMENTS_LEDGER_PROPERTY_SEED")
	if value == "" {
		return uint64(time.Now().UnixNano())
	}
	seed, err := strconv.ParseUint(value, 10, 64)
	if err != nil {
		t.Fatalf("PAYMENTS_LEDGER_PROPERTY_SEED: %v", err)
	}
	return seed
}

func randomLedgerUnits(r *rand.Rand) uint64 {
	switch r.IntN(5) {
	case 0:
		return math.MaxUint64
	case 1:
		return 1 + r.Uint64N(1000)
	case 2:
		return math.MaxUint64 - r.Uint64N(1000)
	default:
		return 1 + r.Uint64N(math.MaxUint64)
	}
}

func ledgerEntry(account, mint string, negative bool, units uint64) ledger.Entry {
	amount := strconv.FormatUint(units, 10)
	if negative {
		amount = "-" + amount
	}
	return ledger.Entry{Account: account, Mint: mint, Amount: amount}
}

func balancedLedgerGroup(r *rand.Rand) []ledger.Entry {
	mint := ledgerMints[r.IntN(len(ledgerMints))]
	flip := r.IntN(2) == 0
	units := randomLedgerUnits(r)
	if units > 1 && r.IntN(2) == 0 {
		part := 1 + r.Uint64N(units-1)
		return []ledger.Entry{
			ledgerEntry("payer_clearing", mint, !flip, units),
			ledgerEntry("merchant_pending", mint, flip, part),
			ledgerEntry("treasury_fees", mint, flip, units-part),
		}
	}
	return []ledger.Entry{
		ledgerEntry("payer_clearing", mint, !flip, units),
		ledgerEntry("merchant_pending", mint, flip, units),
	}
}

func randomLedgerBatch(r *rand.Rand, kind ledgerBatchKind) []ledger.Entry {
	var entries []ledger.Entry
	groups := 1 + r.IntN(3)
	if kind == ledgerCrossMint {
		groups = r.IntN(3)
	}
	if kind != ledgerSingleEntry {
		for range groups {
			entries = append(entries, balancedLedgerGroup(r)...)
		}
	}
	switch kind {
	case ledgerCrossMint:
		from := r.IntN(len(ledgerMints))
		units := randomLedgerUnits(r)
		entries = append(entries,
			ledgerEntry("payer_clearing", ledgerMints[from], true, units),
			ledgerEntry("merchant_pending", ledgerMints[1-from], false, units),
		)
	case ledgerSingleEntry:
		entries = append(entries, ledgerEntry("merchant_pending", ledgerMints[r.IntN(len(ledgerMints))], r.IntN(2) == 0, randomLedgerUnits(r)))
	case ledgerZeroAmount:
		entries = append(entries, ledger.Entry{Account: "merchant_pending", Mint: ledgerMints[r.IntN(len(ledgerMints))], Amount: "0"})
	case ledgerOffByOne:
		i := r.IntN(len(entries))
		amount, _ := new(big.Int).SetString(entries[i].Amount, 10)
		magnitude := new(big.Int).Abs(amount).Uint64()
		if magnitude == math.MaxUint64 || (magnitude > 1 && r.IntN(2) == 0) {
			magnitude--
		} else {
			magnitude++
		}
		entries[i] = ledgerEntry(entries[i].Account, entries[i].Mint, amount.Sign() < 0, magnitude)
	}
	r.Shuffle(len(entries), func(i, j int) { entries[i], entries[j] = entries[j], entries[i] })
	return entries
}

// ledgerBatchCommits is the oracle: LedgerBatch.tla Commit requires a
// nonempty batch whose net is zero for every mint; the schema also forbids zero entries.
func ledgerBatchCommits(entries []ledger.Entry) bool {
	if len(entries) == 0 {
		return false
	}
	net := map[string]*big.Int{}
	for _, entry := range entries {
		amount, valid := new(big.Int).SetString(entry.Amount, 10)
		if !valid || amount.Sign() == 0 {
			return false
		}
		if net[entry.Mint] == nil {
			net[entry.Mint] = new(big.Int)
		}
		net[entry.Mint].Add(net[entry.Mint], amount)
	}
	for _, sum := range net {
		if sum.Sign() != 0 {
			return false
		}
	}
	return true
}

func postLedgerBatchSQL(ctx context.Context, pool *pgxpool.Pool, ref ledger.Reference, entries []ledger.Entry) (int64, error) {
	tx, err := pool.Begin(ctx)
	if err != nil {
		return 0, err
	}
	defer tx.Rollback(ctx)
	var id int64
	if err := tx.QueryRow(ctx, `INSERT INTO payments_ledger.transactions (merchant_id, key_mode, reference)
		VALUES ($1, $2, $3) RETURNING id`, ref.MerchantID, ref.Mode, ref.Value).Scan(&id); err != nil {
		return 0, err
	}
	for i, entry := range entries {
		if _, err := tx.Exec(ctx, `INSERT INTO payments_ledger.entries (transaction_id, position, account, mint, amount)
			VALUES ($1, $2, $3, $4, $5::text::numeric)`, id, i, entry.Account, entry.Mint, entry.Amount); err != nil {
			return 0, err
		}
	}
	if _, err := tx.Exec(ctx, "UPDATE payments_ledger.transactions SET sealed = true WHERE id = $1", id); err != nil {
		return 0, err
	}
	return id, tx.Commit(ctx)
}

// verifyLedgerProperties mirrors BalancedByMint and HistoryStaysFixed from
// docs/formal/LedgerBatch.tla against the migrated PostgreSQL schema.
func verifyLedgerProperties(t *testing.T, ctx context.Context, pool *pgxpool.Pool) {
	t.Helper()
	seed := ledgerPropertySeed(t)
	r := rand.New(rand.NewPCG(seed, seed^0x9e3779b97f4a7c15))
	batch := -1
	fail := func(format string, args ...any) {
		t.Helper()
		t.Fatalf("ledger property seed %d (rerun with PAYMENTS_LEDGER_PROPERTY_SEED=%d), batch %d: "+format,
			append([]any{seed, seed, batch}, args...)...)
	}
	t.Logf("ledger property seed %d, %d batches", seed, ledgerPropertyBatches)

	postService := func(ref ledger.Reference, entries []ledger.Entry) (int64, error) {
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
	counts := func() (transactions, entries int64) {
		if err := pool.QueryRow(ctx, `SELECT (SELECT count(*) FROM payments_ledger.transactions),
			(SELECT count(*) FROM payments_ledger.entries)`).Scan(&transactions, &entries); err != nil {
			fail("count rows: %v", err)
		}
		return transactions, entries
	}
	baseTransactions, baseEntries := counts()
	committed := map[int64][]ledger.Entry{}
	var ids []int64
	var committedEntries int64
	verifyHistory := func() {
		rows, err := pool.Query(ctx, `SELECT e.transaction_id, e.account, e.mint, e.amount::text
			FROM payments_ledger.entries e JOIN payments_ledger.transactions t ON t.id = e.transaction_id
			WHERE e.transaction_id = ANY($1) AND t.sealed
			ORDER BY e.transaction_id, e.position`, ids)
		if err != nil {
			fail("read history: %v", err)
		}
		stored := map[int64][]ledger.Entry{}
		for rows.Next() {
			var id int64
			var entry ledger.Entry
			if err := rows.Scan(&id, &entry.Account, &entry.Mint, &entry.Amount); err != nil {
				fail("scan history: %v", err)
			}
			stored[id] = append(stored[id], entry)
		}
		if err := rows.Err(); err != nil {
			fail("read history: %v", err)
		}
		if len(stored) != len(committed) {
			fail("history has %d sealed batches, expected %d", len(stored), len(committed))
		}
		for id, entries := range committed {
			if !slices.Equal(stored[id], entries) {
				fail("committed batch %d changed: %v, expected %v", id, stored[id], entries)
			}
		}
	}
	tampers := []string{
		"UPDATE payments_ledger.entries SET amount = amount + 1 WHERE transaction_id = $1",
		"UPDATE payments_ledger.entries SET mint = '" + ledgerOtherMint + "' WHERE transaction_id = $1",
		"DELETE FROM payments_ledger.entries WHERE transaction_id = $1",
		"UPDATE payments_ledger.transactions SET reference = reference || '-changed' WHERE id = $1",
		"UPDATE payments_ledger.transactions SET sealed = false WHERE id = $1",
		"DELETE FROM payments_ledger.transactions WHERE id = $1",
		`INSERT INTO payments_ledger.entries (transaction_id, position, account, mint, amount)
			VALUES ($1, 1000, 'payer_clearing', '` + ledgerMint + `', -1), ($1, 1001, 'merchant_pending', '` + ledgerMint + `', 1)`,
	}

	var kinds [ledgerBatchKinds]int
	var accepted, rejected, viaSQL int
	sawMax := false
	for batch = range ledgerPropertyBatches {
		kind := ledgerBatchKind(r.IntN(int(ledgerBatchKinds)))
		kinds[kind]++
		entries := randomLedgerBatch(r, kind)
		ref := ledger.Reference{MerchantID: "merchant-property", Mode: "test", Value: fmt.Sprintf("property-%d-%d", seed, batch)}
		post := postService
		if kind == ledgerZeroAmount || r.IntN(2) == 0 {
			viaSQL++
			post = func(ref ledger.Reference, entries []ledger.Entry) (int64, error) {
				return postLedgerBatchSQL(ctx, pool, ref, entries)
			}
		}
		id, err := post(ref, entries)
		if ledgerBatchCommits(entries) {
			if err != nil {
				fail("balanced batch %v refused: %v", entries, err)
			}
			if _, exists := committed[id]; exists {
				fail("batch reused id %d", id)
			}
			committed[id] = slices.Clone(entries)
			ids = append(ids, id)
			committedEntries += int64(len(entries))
			accepted++
			for _, entry := range entries {
				sawMax = sawMax || entry.Amount == "18446744073709551615" || entry.Amount == "-18446744073709551615"
			}
		} else {
			var dbErr *pgconn.PgError
			if !errors.As(err, &dbErr) || dbErr.Code != "23514" {
				fail("unbalanced %v batch %v returned %v", kind, entries, err)
			}
			rejected++
		}
		if transactions, rows := counts(); transactions != baseTransactions+int64(len(committed)) || rows != baseEntries+committedEntries {
			fail("row counts %d transactions, %d entries; expected %d, %d",
				transactions, rows, baseTransactions+int64(len(committed)), baseEntries+committedEntries)
		}
		if len(ids) > 0 {
			target := ids[r.IntN(len(ids))]
			statement := tampers[r.IntN(len(tampers))]
			_, err := pool.Exec(ctx, statement, target)
			var dbErr *pgconn.PgError
			if !errors.As(err, &dbErr) || (dbErr.Code != "55000" && dbErr.Code != "42501" && dbErr.Code != "23514") {
				fail("tamper on batch %d returned %v: %s", target, err, statement)
			}
		}
		if batch%50 == 49 {
			verifyHistory()
		}
	}
	batch = ledgerPropertyBatches
	verifyHistory()

	for kind, count := range kinds {
		if count == 0 {
			fail("generator never produced batch kind %d", kind)
		}
	}
	if accepted == 0 || rejected == 0 || viaSQL == 0 || viaSQL == ledgerPropertyBatches || !sawMax {
		fail("weak run: %d accepted, %d rejected, %d via SQL, maximum amount committed %t", accepted, rejected, viaSQL, sawMax)
	}

	rows, err := pool.Query(ctx, `SELECT mint, sum(amount)::text, count(DISTINCT transaction_id)
		FROM payments_ledger.entries GROUP BY mint ORDER BY mint`)
	if err != nil {
		fail("sum by mint: %v", err)
	}
	mints := 0
	for rows.Next() {
		var mint, sum string
		var batches int64
		if err := rows.Scan(&mint, &sum, &batches); err != nil {
			fail("scan sum by mint: %v", err)
		}
		if sum != "0" {
			fail("mint %s nets %s across all committed batches", mint, sum)
		}
		mints++
	}
	if err := rows.Err(); err != nil {
		fail("sum by mint: %v", err)
	}
	if mints < len(ledgerMints) {
		fail("committed history covers %d mints", mints)
	}
	var unbalanced int64
	if err := pool.QueryRow(ctx, `SELECT count(*) FROM (SELECT 1 FROM payments_ledger.entries
		GROUP BY transaction_id, mint HAVING sum(amount) <> 0) AS unbalanced`).Scan(&unbalanced); err != nil || unbalanced != 0 {
		fail("%d committed batch and mint pairs do not net to zero: %v", unbalanced, err)
	}
	t.Logf("ledger property: %d accepted, %d rejected, %d via SQL, kinds %v", accepted, rejected, viaSQL, kinds)
}
