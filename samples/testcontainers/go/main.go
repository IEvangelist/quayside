// Testcontainers for Go against Quayside's Docker API; see ../README.md.
package main

import (
	"context"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"time"

	"github.com/jackc/pgx/v5"
	goredis "github.com/redis/go-redis/v9"
	"github.com/testcontainers/testcontainers-go"
	tcexec "github.com/testcontainers/testcontainers-go/exec"
	"github.com/testcontainers/testcontainers-go/modules/postgres"
	tcredis "github.com/testcontainers/testcontainers-go/modules/redis"
	"github.com/testcontainers/testcontainers-go/network"
	"github.com/testcontainers/testcontainers-go/wait"
	"go.opentelemetry.io/otel"
	"go.opentelemetry.io/otel/propagation"
)

type result struct {
	name   string
	ok     bool
	detail string
}

var results []result

// The test's trace, from QUAYSIDE_TRACEPARENT when Quayside's live suite sets it; see main.
var root = context.Background()

func check(name string, body func(ctx context.Context) (string, error)) {
	ctx, cancel := context.WithTimeout(root, 5*time.Minute)
	defer cancel()
	started := time.Now()
	detail, err := body(ctx)
	if err != nil {
		results = append(results, result{name, false, err.Error()})
		fmt.Printf("FAIL %s: %v\n", name, err)
		return
	}
	detail = fmt.Sprintf("%s (%.1fs)", detail, time.Since(started).Seconds())
	results = append(results, result{name, true, detail})
	fmt.Printf("PASS %s: %s\n", name, detail)
}

func exec(ctx context.Context, c testcontainers.Container, cmd ...string) (int, string, error) {
	code, out, err := c.Exec(ctx, cmd, tcexec.Multiplexed())
	if err != nil {
		return code, "", err
	}
	b, err := io.ReadAll(out)
	return code, string(b), err
}

func get(url string) (string, error) {
	resp, err := http.Get(url)
	if err != nil {
		return "", err
	}
	defer resp.Body.Close()
	b, err := io.ReadAll(resp.Body)
	return string(b), err
}

func main() {
	fmt.Printf("DOCKER_HOST=%s\n", os.Getenv("DOCKER_HOST"))
	// What an OpenTelemetry setup registers. Docker's Go client wraps its transport in otelhttp, so
	// with a test's span in the context each request carries it as its traceparent.
	otel.SetTextMapPropagator(propagation.TraceContext{})
	if parent := os.Getenv("QUAYSIDE_TRACEPARENT"); parent != "" {
		root = otel.GetTextMapPropagator().Extract(root, propagation.MapCarrier{"traceparent": parent})
	}

	check("generic container, random port, HTTP wait", func(ctx context.Context) (string, error) {
		nginx, err := testcontainers.Run(ctx, "nginx:1.29-alpine",
			testcontainers.WithExposedPorts("80/tcp"),
			testcontainers.WithWaitStrategy(wait.ForHTTP("/").WithPort("80/tcp")))
		if err != nil {
			return "", err
		}
		defer nginx.Terminate(context.Background())
		url, err := nginx.PortEndpoint(ctx, "80/tcp", "http")
		if err != nil {
			return "", err
		}
		url += "/"
		if page, err := get(url); err != nil || !strings.Contains(page, "nginx") {
			return "", fmt.Errorf("unexpected page: %v", err)
		}
		if err := nginx.CopyToContainer(ctx, []byte("copied-in"), "/usr/share/nginx/html/tc.txt", 0o644); err != nil {
			return "", err
		}
		served, _ := get(url + "tc.txt")
		code, out, err := exec(ctx, nginx, "cat", "/usr/share/nginx/html/tc.txt")
		if err != nil {
			return "", err
		}
		file, err := nginx.CopyFileFromContainer(ctx, "/usr/share/nginx/html/tc.txt")
		if err != nil {
			return "", err
		}
		read, _ := io.ReadAll(file)
		file.Close()
		logs, err := nginx.Logs(ctx)
		if err != nil {
			return "", err
		}
		text, _ := io.ReadAll(logs)
		logs.Close()
		if served != "copied-in" || out != "copied-in" || code != 0 || string(read) != "copied-in" {
			return "", fmt.Errorf("copy/exec/read: '%s' '%s' %d '%s'", served, out, code, read)
		}
		if !strings.Contains(string(text), "GET /") {
			return "", errors.New("no access log in logs")
		}
		return url + " served, copy + exec + read + logs ok", nil
	})

	check("Redis module", func(ctx context.Context) (string, error) {
		redis, err := tcredis.Run(ctx, "redis:8-alpine")
		if err != nil {
			return "", err
		}
		defer redis.Terminate(context.Background())
		conn, err := redis.ConnectionString(ctx)
		if err != nil {
			return "", err
		}
		opts, err := goredis.ParseURL(conn)
		if err != nil {
			return "", err
		}
		client := goredis.NewClient(opts)
		defer client.Close()
		if err := client.Set(ctx, "quayside", "hello", 0).Err(); err != nil {
			return "", err
		}
		value, err := client.Get(ctx, "quayside").Result()
		if err != nil || value != "hello" {
			return "", fmt.Errorf("got %q: %v", value, err)
		}
		return conn, nil
	})

	check("PostgreSQL module", func(ctx context.Context) (string, error) {
		pg, err := postgres.Run(ctx, "postgres:17-alpine", postgres.BasicWaitStrategies())
		if err != nil {
			return "", err
		}
		defer pg.Terminate(context.Background())
		conn, err := pg.ConnectionString(ctx, "sslmode=disable")
		if err != nil {
			return "", err
		}
		db, err := pgx.Connect(ctx, conn)
		if err != nil {
			return "", err
		}
		defer db.Close(context.Background())
		if _, err := db.Exec(ctx, "create table t(x int); insert into t values (42)"); err != nil {
			return "", err
		}
		var x int
		if err := db.QueryRow(ctx, "select x from t").Scan(&x); err != nil || x != 42 {
			return "", fmt.Errorf("got %d: %v", x, err)
		}
		return "query ok", nil
	})

	check("network with aliases", func(ctx context.Context) (string, error) {
		nw, err := network.New(ctx)
		if err != nil {
			return "", err
		}
		defer nw.Remove(context.Background())
		web, err := testcontainers.Run(ctx, "nginx:1.29-alpine",
			network.WithNetwork([]string{"web"}, nw),
			testcontainers.WithWaitStrategy(wait.ForListeningPort("80/tcp")),
			testcontainers.WithExposedPorts("80/tcp"))
		if err != nil {
			return "", err
		}
		defer web.Terminate(context.Background())
		client, err := testcontainers.Run(ctx, "alpine:3.21", network.WithNetwork(nil, nw), testcontainers.WithCmd("sleep", "300"))
		if err != nil {
			return "", err
		}
		defer client.Terminate(context.Background())
		code, out, err := exec(ctx, client, "wget", "-qO-", "http://web/")
		if err != nil || code != 0 || !strings.Contains(out, "nginx") {
			return "", fmt.Errorf("wget %d: %s %v", code, out, err)
		}
		return "client reached web by alias", nil
	})

	check("bind mount from the host", func(ctx context.Context) (string, error) {
		dir, err := os.MkdirTemp("", "tc-bind-")
		if err != nil {
			return "", err
		}
		if err := os.WriteFile(filepath.Join(dir, "hello.txt"), []byte("from-host"), 0o644); err != nil {
			return "", err
		}
		c, err := testcontainers.Run(ctx, "alpine:3.21",
			testcontainers.WithMounts(testcontainers.BindMount(dir, "/data")),
			testcontainers.WithCmd("sleep", "300"))
		if err != nil {
			return "", err
		}
		defer c.Terminate(context.Background())
		_, out, err := exec(ctx, c, "cat", "/data/hello.txt")
		if err != nil || strings.TrimSpace(out) != "from-host" {
			return "", fmt.Errorf("read '%s': %v", out, err)
		}
		return "read the host's file", nil
	})

	check("image from Dockerfile", func(ctx context.Context) (string, error) {
		dir, err := os.MkdirTemp("", "tc-build-")
		if err != nil {
			return "", err
		}
		dockerfile := "FROM alpine:3.21\nRUN echo built-by-testcontainers-go > /built.txt\nCMD [\"sleep\", \"300\"]\n"
		if err := os.WriteFile(filepath.Join(dir, "Dockerfile"), []byte(dockerfile), 0o644); err != nil {
			return "", err
		}
		c, err := testcontainers.GenericContainer(ctx, testcontainers.GenericContainerRequest{
			ContainerRequest: testcontainers.ContainerRequest{FromDockerfile: testcontainers.FromDockerfile{Context: dir, Dockerfile: "Dockerfile"}},
			Started:          true,
		})
		if err != nil {
			return "", err
		}
		defer c.Terminate(context.Background())
		_, out, err := exec(ctx, c, "cat", "/built.txt")
		if err != nil || strings.TrimSpace(out) != "built-by-testcontainers-go" {
			return "", fmt.Errorf("'%s': %v", out, err)
		}
		return "built from " + dir, nil
	})

	check("container reaches a port on the host", func(ctx context.Context) (string, error) {
		const port = 18995
		listener, err := net.Listen("tcp", fmt.Sprintf("127.0.0.1:%d", port))
		if err != nil {
			return "", err
		}
		server := &http.Server{Handler: http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) { w.Write([]byte("host-says-hi")) })}
		go server.Serve(listener)
		defer server.Close()
		c, err := testcontainers.GenericContainer(ctx, testcontainers.GenericContainerRequest{
			ContainerRequest: testcontainers.ContainerRequest{Image: "alpine:3.21", Cmd: []string{"sleep", "300"}, HostAccessPorts: []int{port}},
			Started:          true,
		})
		if err != nil {
			return "", err
		}
		defer c.Terminate(context.Background())
		code, out, err := exec(ctx, c, "wget", "-qO-", fmt.Sprintf("http://%s:%d/", testcontainers.HostInternal, port))
		if err != nil || strings.TrimSpace(out) != "host-says-hi" {
			return "", fmt.Errorf("wget %d: '%s' %v", code, out, err)
		}
		return testcontainers.HostInternal + " answered", nil
	})

	passed := 0
	for _, r := range results {
		if r.ok {
			passed++
		}
	}
	fmt.Printf("\n%d of %d passed\n", passed, len(results))
	for _, r := range results {
		status := "ok  "
		if !r.ok {
			status = "FAIL"
		}
		fmt.Printf("  %s %s: %s\n", status, r.name, r.detail)
	}
	if passed != len(results) {
		os.Exit(1)
	}
}
