package idempotency

import (
	"bytes"
	"context"
	"crypto/rand"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"

	paymentsdb "github.com/dakewamama/TSIX/services/payments-core/internal/gen/sqlc"
	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgconn"
	"github.com/jackc/pgx/v5/pgtype"
	"github.com/jackc/pgx/v5/pgxpool"
)

type Scope struct {
	MerchantID, KeyMode, Operation, IdempotencyKey string
}

type Response struct {
	Status int
	Body   []byte
}

var (
	ErrInProgress = errors.New("payment request is in progress")
	ErrMismatch   = errors.New("idempotency key was used with another request body")
)

type Store struct {
	db      *pgxpool.Pool
	queries *paymentsdb.Queries
}

func NewStore(db *pgxpool.Pool) *Store {
	return &Store{db: db, queries: paymentsdb.New(db)}
}

// Run commits a successful response and all business writes in the same transaction.
// The callback must use the supplied transaction and enqueue external work with
// River's InsertTx or outbox.Append on it.
func (s *Store) Run(ctx context.Context, scope Scope, body []byte, operation func(pgx.Tx) (Response, error)) (Response, error) {
	hash := sha256.Sum256(body)
	var token [16]byte
	if _, err := rand.Read(token[:]); err != nil {
		return Response{}, fmt.Errorf("generate idempotency lease: %w", err)
	}
	lease := hex.EncodeToString(token[:])
	replay, err := s.reserve(ctx, scope, hash[:], lease)
	if err != nil {
		return Response{}, err
	}
	if replay.Status != 0 {
		return replay, nil
	}

	tx, err := s.db.Begin(ctx)
	if err != nil {
		return Response{}, fmt.Errorf("begin idempotent operation: %w", err)
	}
	defer tx.Rollback(ctx)
	queries := s.queries.WithTx(tx)
	_, err = queries.LockOwnedPaymentIdempotency(ctx, paymentsdb.LockOwnedPaymentIdempotencyParams{
		MerchantID: scope.MerchantID, KeyMode: scope.KeyMode, Operation: scope.Operation,
		IdempotencyKey: scope.IdempotencyKey, LeaseID: lease,
	})
	if isLocked(err) || errors.Is(err, pgx.ErrNoRows) {
		return Response{}, ErrInProgress
	}
	if err != nil {
		return Response{}, fmt.Errorf("lock idempotency lease: %w", err)
	}
	response, err := operation(tx)
	if err != nil || response.Status < 200 || response.Status > 299 {
		if rollbackErr := tx.Rollback(ctx); rollbackErr != nil {
			return Response{}, fmt.Errorf("roll back idempotent operation: %w", rollbackErr)
		}
		releaseErr := s.queries.ReleasePaymentIdempotency(ctx, paymentsdb.ReleasePaymentIdempotencyParams{
			MerchantID: scope.MerchantID, KeyMode: scope.KeyMode, Operation: scope.Operation,
			IdempotencyKey: scope.IdempotencyKey, LeaseID: lease,
		})
		if releaseErr != nil {
			return Response{}, fmt.Errorf("release idempotency lease: %w", releaseErr)
		}
		return response, err
	}
	if err := queries.CompletePaymentIdempotency(ctx, paymentsdb.CompletePaymentIdempotencyParams{
		MerchantID: scope.MerchantID, KeyMode: scope.KeyMode, Operation: scope.Operation,
		IdempotencyKey: scope.IdempotencyKey,
		StatusCode:     pgtype.Int2{Int16: int16(response.Status), Valid: true},
		ResponseBody:   response.Body,
	}); err != nil {
		return Response{}, fmt.Errorf("store idempotent response: %w", err)
	}
	if err := tx.Commit(ctx); err != nil {
		return Response{}, fmt.Errorf("commit idempotent operation: %w", err)
	}
	return response, nil
}

func (s *Store) PruneExpired(ctx context.Context) error {
	_, err := s.queries.PruneExpiredPaymentIdempotency(ctx)
	return err
}

func (s *Store) reserve(ctx context.Context, scope Scope, hash []byte, lease string) (Response, error) {
	key := paymentsdb.ReadPaymentIdempotencyParams(scope)
	record, err := s.queries.ReadPaymentIdempotency(ctx, key)
	if errors.Is(err, pgx.ErrNoRows) {
		inserted, insertErr := s.queries.InsertPaymentIdempotency(ctx, paymentsdb.InsertPaymentIdempotencyParams{
			MerchantID: scope.MerchantID, KeyMode: scope.KeyMode, Operation: scope.Operation,
			IdempotencyKey: scope.IdempotencyKey, RequestHash: hash, LeaseID: lease,
		})
		if insertErr != nil {
			return Response{}, fmt.Errorf("insert idempotency lease: %w", insertErr)
		}
		if inserted == 1 {
			return Response{}, nil
		}
		record, err = s.queries.ReadPaymentIdempotency(ctx, key)
		if errors.Is(err, pgx.ErrNoRows) {
			return Response{}, ErrInProgress
		}
	}
	if err != nil {
		return Response{}, fmt.Errorf("read idempotency lease: %w", err)
	}
	if response, err := existing(record, hash); err != nil || response.Status != 0 {
		return response, err
	}

	tx, err := s.db.Begin(ctx)
	if err != nil {
		return Response{}, fmt.Errorf("begin idempotency reservation: %w", err)
	}
	defer tx.Rollback(ctx)
	queries := s.queries.WithTx(tx)
	current, err := queries.LockPaymentIdempotency(ctx, paymentsdb.LockPaymentIdempotencyParams(scope))
	if isLocked(err) || errors.Is(err, pgx.ErrNoRows) {
		return Response{}, ErrInProgress
	}
	if err != nil {
		return Response{}, fmt.Errorf("lock old idempotency lease: %w", err)
	}
	if response, err := existing(paymentsdb.ReadPaymentIdempotencyRow(current), hash); err != nil || response.Status != 0 {
		return response, err
	}
	if err := queries.ReplacePaymentIdempotency(ctx, paymentsdb.ReplacePaymentIdempotencyParams{
		MerchantID: scope.MerchantID, KeyMode: scope.KeyMode, Operation: scope.Operation,
		IdempotencyKey: scope.IdempotencyKey, RequestHash: hash, LeaseID: lease,
	}); err != nil {
		return Response{}, fmt.Errorf("replace expired idempotency lease: %w", err)
	}
	if err := tx.Commit(ctx); err != nil {
		return Response{}, fmt.Errorf("commit idempotency reservation: %w", err)
	}
	return Response{}, nil
}

func existing(record paymentsdb.ReadPaymentIdempotencyRow, hash []byte) (Response, error) {
	if !record.Retained {
		return Response{}, nil
	}
	if !bytes.Equal(record.RequestHash, hash) {
		return Response{}, ErrMismatch
	}
	if record.StatusCode.Valid {
		return Response{Status: int(record.StatusCode.Int16), Body: record.ResponseBody}, nil
	}
	if record.LeaseActive {
		return Response{}, ErrInProgress
	}
	return Response{}, nil
}

func isLocked(err error) bool {
	var pgErr *pgconn.PgError
	return errors.As(err, &pgErr) && pgErr.Code == "55P03"
}
