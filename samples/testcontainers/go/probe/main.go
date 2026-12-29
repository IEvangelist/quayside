// Probe: connects to DOCKER_HOST the way Testcontainers for Go does, asks for the server's version
// and prints it. Quayside's client matrix (src-tauri/src/dockerapi/clients.rs) runs it with each way
// of writing a pipe's address, and with QUAYSIDE_TRACEPARENT set, as a test's trace would be, to
// see whether the requests carry it.
package main

import (
	"context"
	"fmt"
	"os"

	"github.com/moby/moby/client"
	"github.com/testcontainers/testcontainers-go"
	"go.opentelemetry.io/otel"
	"go.opentelemetry.io/otel/propagation"
)

func main() {
	ctx := context.Background()
	// What an OpenTelemetry setup registers, with the test's span as the parent. Docker's Go client
	// wraps its transport in otelhttp, which writes the span into each request's traceparent.
	otel.SetTextMapPropagator(propagation.TraceContext{})
	if parent := os.Getenv("QUAYSIDE_TRACEPARENT"); parent != "" {
		ctx = otel.GetTextMapPropagator().Extract(ctx, propagation.MapCarrier{"traceparent": parent})
	}
	cli, err := testcontainers.NewDockerClientWithOpts(ctx)
	if err != nil {
		fmt.Println("FAIL", err)
		os.Exit(1)
	}
	defer cli.Close()
	version, err := cli.ServerVersion(ctx, client.ServerVersionOptions{})
	if err != nil {
		fmt.Println("FAIL", err)
		os.Exit(1)
	}
	fmt.Println("VERSION", version.Version)
}
