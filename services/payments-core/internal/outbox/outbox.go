// Package outbox records domain events with the state change that caused them
// and relays them in commit order for each aggregate.
package outbox

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"time"

	paymentsdb "github.com/dakewamama/TSIX/services/payments-core/internal/gen/sqlc"
	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgtype"
	"github.com/jackc/pgx/v5/pgxpool"
	"github.com/riverqueue/river"
	"github.com/riverqueue/river/rivertype"
)

// Event is a domain event. MerchantID and KeyMode name the tenant whose
// webhook endpoints receive it; both are empty for an internal event.
type Event struct {
	AggregateType string
	AggregateID   string
	EventType     string
	Payload       json.RawMessage
	MerchantID    string
	KeyMode       string
}

// Published is an event as the relay hands it to a publisher. ID and
// (AggregateType, AggregateID, Sequence) both identify it across redeliveries.
type Published struct {
	ID            int64
	AggregateType string
	AggregateID   string
	Sequence      int64
	EventType     string
	Payload       json.RawMessage
	CreatedAt     time.Time
	MerchantID    string
	KeyMode       string
}

// Publisher delivers one event. A nil error acknowledges it. An error leaves
// the event unacknowledged, so the relay offers the same event again before
// any later event of its aggregate.
type Publisher interface {
	Publish(context.Context, Published) error
}

// JobInserter is satisfied by *river.Client[pgx.Tx].
// TxPublisher records an event in the relay transaction, so the record commits
// exactly when the cursor advances and a failure leaves both unchanged. It
// cannot lose an acknowledgement.
type TxPublisher interface {
	PublishTx(context.Context, pgx.Tx, Published) error
}

type JobInserter interface {
	InsertTx(context.Context, pgx.Tx, river.JobArgs, *river.InsertOpts) (*rivertype.JobInsertResult, error)
}

type RelayArgs struct {
	AggregateType string `json:"aggregate_type"`
	AggregateID   string `json:"aggregate_id"`
}

func (RelayArgs) Kind() string { return "payments_outbox_relay" }

var ErrSequenceGap = errors.New("outbox sequence gap")

// Append records the event and enqueues its relay job in tx. It must run in the
// same transaction as the state change the event describes, so a rollback
// removes all three and a commit makes all three visible together.
// Append locks the aggregate's stream row until tx ends. A transaction that
// appends to several aggregates must take them in ascending aggregate order,
// or two such transactions can deadlock and PostgreSQL aborts one with 40P01.
func Append(ctx context.Context, tx pgx.Tx, jobs JobInserter, event Event) (int64, error) {
	if !json.Valid(event.Payload) {
		return 0, errors.New("outbox payload must be valid JSON")
	}
	if (event.MerchantID == "") != (event.KeyMode == "") {
		return 0, errors.New("outbox tenant needs both a merchant and a key mode")
	}
	queries := paymentsdb.New(tx)
	sequence, err := queries.NextOutboxSequence(ctx, paymentsdb.NextOutboxSequenceParams{
		AggregateType: event.AggregateType, AggregateID: event.AggregateID,
	})
	if err != nil {
		return 0, fmt.Errorf("reserve outbox sequence: %w", err)
	}
	if _, err := queries.InsertOutboxEvent(ctx, paymentsdb.InsertOutboxEventParams{
		AggregateType: event.AggregateType, AggregateID: event.AggregateID,
		Sequence: sequence, EventType: event.EventType, Payload: event.Payload,
		MerchantID: pgtype.Text{String: event.MerchantID, Valid: event.MerchantID != ""},
		KeyMode:    pgtype.Text{String: event.KeyMode, Valid: event.KeyMode != ""},
	}); err != nil {
		return 0, fmt.Errorf("insert outbox event: %w", err)
	}
	if _, err := jobs.InsertTx(ctx, tx, RelayArgs{AggregateType: event.AggregateType, AggregateID: event.AggregateID}, nil); err != nil {
		return 0, fmt.Errorf("enqueue outbox relay: %w", err)
	}
	return sequence, nil
}

type Relay struct {
	river.WorkerDefaults[RelayArgs]
	db        *pgxpool.Pool
	publisher Publisher
	recorder  TxPublisher
}

func NewRelay(db *pgxpool.Pool, publisher Publisher) *Relay {
	return &Relay{db: db, publisher: publisher}
}

// NewTxRelay publishes inside the relay transaction. The OutboxOrder Publish
// action then covers the record and the cursor advance together, and Fail
// with a lost acknowledgement cannot occur.
func NewTxRelay(db *pgxpool.Pool, recorder TxPublisher) *Relay {
	return &Relay{db: db, recorder: recorder}
}

// Work publishes every committed event of the aggregate after its cursor, one
// event per transaction. The cursor row lock serializes relays of one aggregate.
func (r *Relay) Work(ctx context.Context, job *river.Job[RelayArgs]) error {
	for {
		published, err := r.publishNext(ctx, job.Args)
		if err != nil || !published {
			return err
		}
	}
}

func (r *Relay) publishNext(ctx context.Context, args RelayArgs) (bool, error) {
	tx, err := r.db.Begin(ctx)
	if err != nil {
		return false, fmt.Errorf("begin outbox relay: %w", err)
	}
	defer tx.Rollback(ctx)
	queries := paymentsdb.New(tx)
	cursor, err := queries.LockOutboxCursor(ctx, paymentsdb.LockOutboxCursorParams{
		AggregateType: args.AggregateType, AggregateID: args.AggregateID,
	})
	if err != nil {
		return false, fmt.Errorf("lock outbox cursor: %w", err)
	}
	row, err := queries.NextUnpublishedOutboxEvent(ctx, paymentsdb.NextUnpublishedOutboxEventParams{
		AggregateType: args.AggregateType, AggregateID: args.AggregateID, Sequence: cursor,
	})
	if errors.Is(err, pgx.ErrNoRows) {
		return false, tx.Commit(ctx)
	}
	if err != nil {
		return false, fmt.Errorf("read outbox event: %w", err)
	}
	if row.Sequence != cursor+1 {
		return false, fmt.Errorf("%w: %s/%s expected %d, found %d", ErrSequenceGap, args.AggregateType, args.AggregateID, cursor+1, row.Sequence)
	}
	event := Published{
		ID: row.ID, AggregateType: args.AggregateType, AggregateID: args.AggregateID,
		Sequence: row.Sequence, EventType: row.EventType, Payload: row.Payload, CreatedAt: row.CreatedAt.Time,
		MerchantID: row.MerchantID.String, KeyMode: row.KeyMode.String,
	}
	if r.recorder != nil {
		err = r.recorder.PublishTx(ctx, tx, event)
	} else {
		err = r.publisher.Publish(ctx, event)
	}
	if err != nil {
		return false, fmt.Errorf("publish outbox event %d: %w", row.ID, err)
	}
	advanced, err := queries.AdvanceOutboxCursor(ctx, paymentsdb.AdvanceOutboxCursorParams{
		AggregateType: args.AggregateType, AggregateID: args.AggregateID, PublishedSequence: row.Sequence,
	})
	if err != nil {
		return false, fmt.Errorf("advance outbox cursor: %w", err)
	}
	if advanced != 1 {
		return false, fmt.Errorf("outbox cursor for %s/%s moved during relay", args.AggregateType, args.AggregateID)
	}
	if err := tx.Commit(ctx); err != nil {
		return false, fmt.Errorf("commit outbox cursor: %w", err)
	}
	return true, nil
}

// Rearm queues a relay job for every aggregate that has committed, unpublished
// events and no live relay job. That state follows only when River discards a
// relay job after its maximum attempts, which the OutboxOrder model does not
// represent: it re-enables Fetch so EveryCommitPublished holds beyond River's
// attempt limit. Rearm returns the aggregates it re-armed and the number of
// discarded relay jobs River still retains.
func Rearm(ctx context.Context, db *pgxpool.Pool, jobs JobInserter) (int, int64, error) {
	tx, err := db.Begin(ctx)
	if err != nil {
		return 0, 0, fmt.Errorf("begin outbox rearm: %w", err)
	}
	defer tx.Rollback(ctx)
	queries := paymentsdb.New(tx)
	stranded, err := queries.StrandedOutboxAggregates(ctx)
	if err != nil {
		return 0, 0, fmt.Errorf("find stranded outbox aggregates: %w", err)
	}
	for _, aggregate := range stranded {
		if _, err := jobs.InsertTx(ctx, tx, RelayArgs{AggregateType: aggregate.AggregateType, AggregateID: aggregate.AggregateID}, nil); err != nil {
			return 0, 0, fmt.Errorf("rearm outbox relay: %w", err)
		}
	}
	discarded, err := queries.CountDiscardedOutboxRelays(ctx)
	if err != nil {
		return 0, 0, fmt.Errorf("count discarded outbox relays: %w", err)
	}
	if err := tx.Commit(ctx); err != nil {
		return 0, 0, fmt.Errorf("commit outbox rearm: %w", err)
	}
	return len(stranded), discarded, nil
}
