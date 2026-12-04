package main

import (
	"context"
	"encoding/json"
	"errors"
	"io"
	"time"

	"github.com/dakewamama/TSIX/services/payments-core/db/migrations"
	"github.com/dakewamama/TSIX/services/payments-core/internal/merchants"
	"github.com/jackc/pgx/v5/pgxpool"
)

func runMaintenance(ctx context.Context, db *pgxpool.Pool, args []string, output io.Writer) error {
	if db == nil {
		return errors.New("PAYMENTS_CORE_DATABASE_URL is required for maintenance commands")
	}
	ctx, cancel := context.WithTimeout(ctx, 10*time.Second)
	defer cancel()
	keys := merchants.NewKeys(db)
	switch {
	case len(args) == 2 && args[0] == "migrate" && args[1] == "up":
		if err := migrations.Up(ctx, db); err != nil {
			return errors.New("could not apply the Payments Core migrations")
		}
		return nil
	case len(args) == 3 && args[0] == "merchant" && args[1] == "create":
		return keys.CreateMerchant(ctx, args[2])
	case len(args) >= 5 && args[0] == "key" && args[1] == "issue":
		key, err := keys.Issue(ctx, args[2], args[3], args[4:])
		if err != nil {
			return err
		}
		return json.NewEncoder(output).Encode(key)
	case len(args) == 4 && args[0] == "key" && args[1] == "revoke":
		return keys.Revoke(ctx, args[2], args[3])
	default:
		return errors.New("usage: payments-core [migrate up | merchant create <merchant> | key issue <merchant> <test|live> <scope>... | key revoke <merchant> <key-id>]")
	}
}
