package webhooks

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"strconv"
	"time"

	paymentsdb "github.com/dakewamama/TSIX/services/payments-core/internal/gen/sqlc"
	"github.com/dakewamama/TSIX/services/payments-core/internal/outbox"
	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgtype"
	"github.com/jackc/pgx/v5/pgxpool"
	"github.com/riverqueue/river"
)

// RetrySchedule is the wait after each failed attempt: about 72 hours in total.
var RetrySchedule = []time.Duration{
	5 * time.Second, 30 * time.Second, 2 * time.Minute, 10 * time.Minute, 30 * time.Minute,
	time.Hour, 2 * time.Hour, 4 * time.Hour, 8 * time.Hour,
	12 * time.Hour, 12 * time.Hour, 12 * time.Hour, 12 * time.Hour, 8 * time.Hour,
}

// MaxAttempts is the number of sends before a delivery fails.
var MaxAttempts = len(RetrySchedule) + 1

type DeliveryArgs struct {
	DeliveryID int64 `json:"delivery_id"`
}

func (DeliveryArgs) Kind() string { return "payments_webhook_delivery" }

func (DeliveryArgs) InsertOpts() river.InsertOpts { return river.InsertOpts{MaxAttempts: MaxAttempts} }

type eventBody struct {
	Type      string          `json:"type"`
	Timestamp string          `json:"timestamp"`
	Data      json.RawMessage `json:"data"`
}

// Fanout turns each relayed outbox event of a merchant into one delivery per
// enabled endpoint of that merchant and key mode. It runs in the relay
// transaction (outbox.TxPublisher), so the deliveries exist exactly when the
// outbox cursor has advanced past the event.
//
// Each endpoint and aggregate pair forms a delivery chain in sequence order.
// Only the chain head has a River job; finishing it queues the next one, so an
// endpoint receives the events of one aggregate in commit order.
type Fanout struct {
	// Jobs inserts delivery jobs. When nil, Fanout uses the River client that
	// runs the relay job.
	Jobs outbox.JobInserter
}

func (f Fanout) PublishTx(ctx context.Context, tx pgx.Tx, event outbox.Published) error {
	if event.MerchantID == "" {
		return nil
	}
	queries := paymentsdb.New(tx)
	endpoints, err := queries.EnabledWebhookEndpoints(ctx, paymentsdb.EnabledWebhookEndpointsParams{
		MerchantID: event.MerchantID, KeyMode: event.KeyMode,
	})
	if err != nil || len(endpoints) == 0 {
		return err
	}
	body, err := json.Marshal(eventBody{
		Type: event.EventType, Timestamp: event.CreatedAt.UTC().Format(time.RFC3339Nano), Data: event.Payload,
	})
	if err != nil {
		return fmt.Errorf("encode webhook body: %w", err)
	}
	jobs := f.Jobs
	if jobs == nil {
		client, err := river.ClientFromContextSafely[pgx.Tx](ctx)
		if err != nil {
			return fmt.Errorf("webhook fan-out needs a job client: %w", err)
		}
		jobs = client
	}
	for _, endpointID := range endpoints {
		chain := paymentsdb.LockWebhookChainParams{EndpointID: endpointID, AggregateType: event.AggregateType, AggregateID: event.AggregateID}
		if err := queries.LockWebhookChain(ctx, chain); err != nil {
			return fmt.Errorf("lock webhook chain: %w", err)
		}
		id, err := queries.InsertWebhookDelivery(ctx, paymentsdb.InsertWebhookDeliveryParams{
			EndpointID: endpointID, MessageID: MessageID(event.ID), AggregateType: event.AggregateType,
			AggregateID: event.AggregateID, Sequence: event.Sequence, EventType: event.EventType, Body: body,
		})
		if errors.Is(err, pgx.ErrNoRows) {
			continue
		}
		if err != nil {
			return fmt.Errorf("store webhook delivery: %w", err)
		}
		if err := queueHead(ctx, tx, jobs, chain, id); err != nil {
			return err
		}
	}
	return nil
}

// MessageID is the webhook-id of an outbox event, shared by every endpoint,
// retry and replay of that event.
func MessageID(eventID int64) string { return "msg_" + strconv.FormatInt(eventID, 10) }

// queueHead enqueues the chain's head. With only set, it enqueues the head only
// if it is that delivery, which a fan-out uses: a later delivery waits for the
// job of the pending one before it, which queues the next head when it
// finishes. Only a chain head ever has a job. The caller holds the chain lock.
func queueHead(ctx context.Context, tx pgx.Tx, jobs outbox.JobInserter, chain paymentsdb.LockWebhookChainParams, only int64) error {
	head, err := paymentsdb.New(tx).NextWebhookChainDelivery(ctx, paymentsdb.NextWebhookChainDeliveryParams(chain))
	if errors.Is(err, pgx.ErrNoRows) {
		return nil
	}
	if err != nil {
		return fmt.Errorf("read webhook chain head: %w", err)
	}
	if only != 0 && head != only {
		return nil
	}
	if _, err := jobs.InsertTx(ctx, tx, DeliveryArgs{DeliveryID: head}, nil); err != nil {
		return fmt.Errorf("enqueue webhook delivery: %w", err)
	}
	return nil
}

// Deliverer sends one delivery per job attempt. River retries a failed send
// after RetrySchedule and discards the job after MaxAttempts.
type Deliverer struct {
	river.WorkerDefaults[DeliveryArgs]
	db     *pgxpool.Pool
	box    *SecretBox
	client *http.Client
}

// NewDeliverer takes the HTTP client that sends deliveries. Production uses
// NewSafeClient, which refuses non-public addresses at connection time.
func NewDeliverer(db *pgxpool.Pool, box *SecretBox, client *http.Client) *Deliverer {
	return &Deliverer{db: db, box: box, client: client}
}

func (d *Deliverer) NextRetry(job *river.Job[DeliveryArgs]) time.Time {
	step := min(max(job.Attempt, 1), len(RetrySchedule)) - 1
	return time.Now().Add(RetrySchedule[step])
}

func (d *Deliverer) Timeout(*river.Job[DeliveryArgs]) time.Duration { return time.Minute }

func (d *Deliverer) Work(ctx context.Context, job *river.Job[DeliveryArgs]) error {
	row, err := paymentsdb.New(d.db).GetWebhookDeliveryForSend(ctx, job.Args.DeliveryID)
	if errors.Is(err, pgx.ErrNoRows) {
		return nil
	}
	if err != nil {
		return fmt.Errorf("read webhook delivery: %w", err)
	}
	if row.Status != "pending" {
		return nil
	}
	owns, err := paymentsdb.New(d.db).WebhookDeliveryJobOwns(ctx, paymentsdb.WebhookDeliveryJobOwnsParams{
		DeliveryID: row.DeliveryID, JobID: job.ID,
	})
	if err != nil {
		return fmt.Errorf("check webhook delivery job: %w", err)
	}
	if !owns {
		return nil
	}
	jobs, err := river.ClientFromContextSafely[pgx.Tx](ctx)
	if err != nil {
		return fmt.Errorf("webhook delivery needs a job client: %w", err)
	}
	if row.DisabledAt.Valid {
		return finish(ctx, d.db, jobs, row, "failed", pgtype.Int4{}, "endpoint disabled", false)
	}
	if int(row.Attempts) >= MaxAttempts {
		return finish(ctx, d.db, jobs, row, "failed", pgtype.Int4{}, "attempts exhausted", false)
	}
	if d.box == nil {
		return errors.New("webhook secret encryption is not configured")
	}
	key, err := d.box.open(row.EndpointID, row.SecretCiphertext)
	if err != nil {
		return err
	}
	status, sendErr := d.send(ctx, row, key)
	var response pgtype.Int4
	if status != 0 {
		response = pgtype.Int4{Int32: int32(status), Valid: true}
	}
	switch {
	case sendErr == nil:
		return finish(ctx, d.db, jobs, row, "succeeded", response, "", true)
	case job.Attempt >= job.MaxAttempts || int(row.Attempts)+1 >= MaxAttempts:
		if err := finish(ctx, d.db, jobs, row, "failed", response, sendErr.Error(), true); err != nil {
			return err
		}
	default:
		if err := finish(ctx, d.db, jobs, row, "pending", response, sendErr.Error(), true); err != nil {
			return err
		}
	}
	return sendErr
}

func (d *Deliverer) send(ctx context.Context, row paymentsdb.GetWebhookDeliveryForSendRow, key []byte) (int, error) {
	timestamp := time.Now().Unix()
	request, err := http.NewRequestWithContext(ctx, http.MethodPost, row.Url, bytes.NewReader(row.Body))
	if err != nil {
		return 0, errors.New("invalid endpoint URL")
	}
	request.Header.Set("Content-Type", "application/json")
	request.Header.Set("User-Agent", "TSIX-Webhooks/1")
	request.Header.Set("webhook-id", row.MessageID)
	request.Header.Set("webhook-timestamp", strconv.FormatInt(timestamp, 10))
	request.Header.Set("webhook-signature", Sign(key, row.MessageID, timestamp, row.Body))
	response, err := d.client.Do(request)
	if err != nil {
		if errors.Is(err, ErrUnsafeURL) {
			return 0, ErrUnsafeURL
		}
		return 0, errors.New("request failed")
	}
	defer response.Body.Close()
	_, _ = io.Copy(io.Discard, io.LimitReader(response.Body, 64<<10))
	if response.StatusCode < 200 || response.StatusCode > 299 {
		return response.StatusCode, fmt.Errorf("endpoint responded %d", response.StatusCode)
	}
	return response.StatusCode, nil
}

// finish records an attempt (attempted) or a failure without one and, when
// the delivery leaves pending, queues the next delivery of its chain in the
// same transaction.
func finish(ctx context.Context, db *pgxpool.Pool, jobs outbox.JobInserter, row paymentsdb.GetWebhookDeliveryForSendRow, status string, response pgtype.Int4, message string, attempted bool) error {
	tx, err := db.Begin(ctx)
	if err != nil {
		return fmt.Errorf("begin webhook delivery update: %w", err)
	}
	defer tx.Rollback(ctx)
	queries := paymentsdb.New(tx)
	chain := paymentsdb.LockWebhookChainParams{EndpointID: row.EndpointID, AggregateType: row.AggregateType, AggregateID: row.AggregateID}
	inChain := !row.ReplayOf.Valid
	if inChain && status != "pending" {
		if err := queries.LockWebhookChain(ctx, chain); err != nil {
			return fmt.Errorf("lock webhook chain: %w", err)
		}
	}
	text := pgtype.Text{String: truncate(message, 200), Valid: message != ""}
	var changed int64
	if attempted {
		changed, err = queries.RecordWebhookAttempt(ctx, paymentsdb.RecordWebhookAttemptParams{
			ResponseStatus: response, Error: text, Status: status, DeliveryID: row.DeliveryID,
		})
	} else {
		changed, err = queries.FailWebhookDelivery(ctx, paymentsdb.FailWebhookDeliveryParams{DeliveryID: row.DeliveryID, LastError: text})
	}
	if err != nil {
		return fmt.Errorf("record webhook attempt: %w", err)
	}
	if changed == 1 && inChain && status != "pending" {
		if err := queueHead(ctx, tx, jobs, chain, 0); err != nil {
			return err
		}
	}
	if err := tx.Commit(ctx); err != nil {
		return fmt.Errorf("commit webhook attempt: %w", err)
	}
	return nil
}

func truncate(message string, limit int) string {
	if len(message) <= limit {
		return message
	}
	return message[:limit]
}

// Recover finds pending deliveries that have no live job. A delivery whose job
// River discarded (for example after a crash during its last attempt) fails
// and releases its chain. Any other such delivery gets a new job, which
// continues from the delivery's recorded attempts. It returns the failed and
// requeued counts.
//
// Each delivery is checked again under its chain lock, which fan-out, finish
// and replay also take before they queue a job, so concurrent sweepers on
// several replicas queue at most one job per delivery.
func Recover(ctx context.Context, db *pgxpool.Pool, jobs outbox.JobInserter) (int, int, error) {
	stranded, err := paymentsdb.New(db).StrandedWebhookDeliveries(ctx)
	if err != nil {
		return 0, 0, fmt.Errorf("find stranded webhook deliveries: %w", err)
	}
	var failed, requeued int
	for _, delivery := range stranded {
		outcome, err := recoverDelivery(ctx, db, jobs, delivery.DeliveryID)
		if err != nil {
			return failed, requeued, err
		}
		switch outcome {
		case "failed":
			failed++
		case "requeued":
			requeued++
		}
	}
	return failed, requeued, nil
}

func recoverDelivery(ctx context.Context, db *pgxpool.Pool, jobs outbox.JobInserter, deliveryID int64) (string, error) {
	row, err := paymentsdb.New(db).GetWebhookDeliveryForSend(ctx, deliveryID)
	if err != nil {
		return "", fmt.Errorf("read stranded webhook delivery: %w", err)
	}
	tx, err := db.Begin(ctx)
	if err != nil {
		return "", fmt.Errorf("begin webhook recovery: %w", err)
	}
	defer tx.Rollback(ctx)
	queries := paymentsdb.New(tx)
	chain := paymentsdb.LockWebhookChainParams{EndpointID: row.EndpointID, AggregateType: row.AggregateType, AggregateID: row.AggregateID}
	if err := queries.LockWebhookChain(ctx, chain); err != nil {
		return "", fmt.Errorf("lock webhook chain: %w", err)
	}
	discarded, err := queries.StrandedWebhookDelivery(ctx, deliveryID)
	if errors.Is(err, pgx.ErrNoRows) {
		return "", nil
	}
	if err != nil {
		return "", fmt.Errorf("recheck stranded webhook delivery: %w", err)
	}
	outcome := "requeued"
	if discarded {
		outcome = "failed"
		changed, err := queries.FailWebhookDelivery(ctx, paymentsdb.FailWebhookDeliveryParams{
			DeliveryID: deliveryID, LastError: pgtype.Text{String: "attempts exhausted", Valid: true},
		})
		if err != nil {
			return "", fmt.Errorf("fail stranded webhook delivery: %w", err)
		}
		if changed == 1 && !row.ReplayOf.Valid {
			if err := queueHead(ctx, tx, jobs, chain, 0); err != nil {
				return "", err
			}
		}
	} else if _, err := jobs.InsertTx(ctx, tx, DeliveryArgs{DeliveryID: deliveryID}, nil); err != nil {
		return "", fmt.Errorf("requeue webhook delivery: %w", err)
	}
	if err := tx.Commit(ctx); err != nil {
		return "", fmt.Errorf("commit webhook recovery: %w", err)
	}
	return outcome, nil
}
