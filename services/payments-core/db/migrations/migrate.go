// Package migrations manages the versioned Payments Core schema.
package migrations

import (
	"context"
	"embed"
	"errors"
	"fmt"
	"time"

	"github.com/golang-migrate/migrate/v4"
	"github.com/golang-migrate/migrate/v4/database/pgx/v5"
	"github.com/golang-migrate/migrate/v4/source/iofs"
	corepgx "github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgconn"
	"github.com/jackc/pgx/v5/pgxpool"
	"github.com/jackc/pgx/v5/stdlib"
)

//go:embed *.sql
var files embed.FS

const minimumRuntimeVersion = 4

// WorkerVersion is the schema the job worker needs: the outbox relay, webhook
// deliveries and their sweeper. The API routes keep minimumRuntimeVersion and
// answer 501 for features whose tables are absent.
const WorkerVersion = 10

// Version returns the applied schema version and dirty flag, or 0 for a
// database without Payments Core migrations.
func Version(ctx context.Context, pool *pgxpool.Pool) (int64, bool, error) {
	var version int64
	var dirty bool
	err := pool.QueryRow(ctx, "SELECT version, dirty FROM public.payments_schema_migrations").Scan(&version, &dirty)
	if err != nil {
		var dbErr *pgconn.PgError
		if !errors.Is(err, corepgx.ErrNoRows) && (!errors.As(err, &dbErr) || dbErr.Code != "42P01") {
			return 0, false, fmt.Errorf("read Payments Core schema version: %w", err)
		}
	}
	return version, dirty, nil
}

func PrepareRuntime(ctx context.Context, pool *pgxpool.Pool, allowMigrations bool) error {
	version, dirty, err := Version(ctx, pool)
	if err != nil {
		return err
	}
	if dirty {
		return errors.New("Payments Core schema has an incomplete migration")
	}
	if version >= minimumRuntimeVersion {
		return nil
	}
	if !allowMigrations {
		return fmt.Errorf("Payments Core schema version %d is below the required version %d", version, minimumRuntimeVersion)
	}
	return Up(ctx, pool)
}

func Up(ctx context.Context, pool *pgxpool.Pool) error {
	runner, err := open(ctx, pool)
	if err != nil {
		return err
	}
	err = runner.Up()
	if errors.Is(err, migrate.ErrNoChange) {
		err = nil
	}
	sourceErr, databaseErr := runner.Close()
	return errors.Join(err, sourceErr, databaseErr)
}

func open(ctx context.Context, pool *pgxpool.Pool) (*migrate.Migrate, error) {
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	source, err := iofs.New(files, ".")
	if err != nil {
		return nil, fmt.Errorf("open embedded migrations: %w", err)
	}
	config := pool.Config().ConnConfig.Copy()
	config.ConnectTimeout = 5 * time.Second
	config.RuntimeParams["lock_timeout"] = "8000"
	config.RuntimeParams["statement_timeout"] = "8000"
	db := stdlib.OpenDB(*config)
	if err := db.PingContext(ctx); err != nil {
		_ = source.Close()
		_ = db.Close()
		return nil, fmt.Errorf("connect for migrations: %w", err)
	}
	driver, err := pgx.WithInstance(db, &pgx.Config{
		SchemaName:       "public",
		MigrationsTable:  "payments_schema_migrations",
		StatementTimeout: 8 * time.Second,
	})
	if err != nil {
		_ = source.Close()
		_ = db.Close()
		return nil, fmt.Errorf("initialize migrations: %w", err)
	}
	runner, err := migrate.NewWithInstance("iofs", source, "pgx5", driver)
	if err != nil {
		_ = source.Close()
		_ = driver.Close()
		return nil, fmt.Errorf("create migration runner: %w", err)
	}
	runner.LockTimeout = 9 * time.Second
	return runner, nil
}
