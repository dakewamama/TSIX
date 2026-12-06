package ledger

import (
	"context"
	"errors"
	"fmt"
	"math/big"

	paymentsdb "github.com/dakewamama/TSIX/services/payments-core/internal/gen/sqlc"
	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgtype"
)

type Reference struct {
	MerchantID string
	Mode       string
	Value      string
}

type Entry struct {
	Account string
	Mint    string
	Amount  string
}

var ErrReferenceConflict = errors.New("ledger reference has different entries")

// Post records signed base-unit entries using the caller's payment transaction.
// A replay of the same ordered entries returns the original batch ID.
func Post(ctx context.Context, tx pgx.Tx, ref Reference, entries []Entry) (int64, error) {
	if len(entries) == 0 {
		return 0, errors.New("ledger batch requires entries")
	}
	amounts := make([]pgtype.Numeric, len(entries))
	for i, entry := range entries {
		amount, valid := new(big.Int).SetString(entry.Amount, 10)
		if !valid || amount.String() != entry.Amount || amount.Sign() == 0 || amount.BitLen() > 64 {
			return 0, fmt.Errorf("entry %d: expected nonzero signed token base units", i)
		}
		amounts[i] = pgtype.Numeric{Int: amount, Valid: true}
	}
	queries := paymentsdb.New(tx)
	id, err := queries.InsertLedgerTransaction(ctx, paymentsdb.InsertLedgerTransactionParams{
		MerchantID: ref.MerchantID, KeyMode: ref.Mode, Reference: ref.Value,
	})
	if errors.Is(err, pgx.ErrNoRows) {
		existingID, readErr := queries.GetLedgerTransaction(ctx, paymentsdb.GetLedgerTransactionParams{
			MerchantID: ref.MerchantID, KeyMode: ref.Mode, Reference: ref.Value,
		})
		if readErr != nil {
			return 0, fmt.Errorf("read existing ledger batch: %w", readErr)
		}
		posted, readErr := queries.ListLedgerEntries(ctx, existingID)
		if readErr != nil {
			return 0, fmt.Errorf("read existing ledger entries: %w", readErr)
		}
		if len(posted) != len(entries) {
			return 0, ErrReferenceConflict
		}
		for i, entry := range posted {
			if Entry(entry) != entries[i] {
				return 0, ErrReferenceConflict
			}
		}
		return existingID, nil
	}
	if err != nil {
		return 0, fmt.Errorf("create ledger batch: %w", err)
	}
	for i, entry := range entries {
		err := queries.InsertLedgerEntry(ctx, paymentsdb.InsertLedgerEntryParams{
			TransactionID: id, Position: int32(i), Account: entry.Account, Mint: entry.Mint, Amount: amounts[i],
		})
		if err != nil {
			return 0, fmt.Errorf("append ledger entry: %w", err)
		}
	}
	if err := queries.SealLedgerTransaction(ctx, id); err != nil {
		return 0, fmt.Errorf("seal ledger batch: %w", err)
	}
	return id, nil
}
