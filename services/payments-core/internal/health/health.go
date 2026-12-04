// Package health serves the liveness and readiness probes.
package health

import (
	"context"
	"time"

	"github.com/dakewamama/TSIX/services/payments-core/internal/gen"
)

type Probes struct {
	Ping func(context.Context) error
}

func (Probes) GetHealth(context.Context, gen.GetHealthRequestObject) (gen.GetHealthResponseObject, error) {
	return gen.GetHealth200JSONResponse{Status: gen.Ok}, nil
}

func (p Probes) GetReadiness(ctx context.Context, _ gen.GetReadinessRequestObject) (gen.GetReadinessResponseObject, error) {
	ctx, cancel := context.WithTimeout(ctx, time.Second)
	defer cancel()
	if ctx.Err() != nil || (p.Ping != nil && p.Ping(ctx) != nil) {
		return gen.GetReadiness503JSONResponse{Status: gen.Unavailable}, nil
	}
	return gen.GetReadiness200JSONResponse{Status: gen.Ready}, nil
}
