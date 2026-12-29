"""Testcontainers for Python against Quayside's Docker API; see ../README.md."""

import os
import pathlib
import sys
import tempfile
import threading
import time
import traceback
import urllib.request
from http.server import BaseHTTPRequestHandler, HTTPServer

import psycopg
from opentelemetry import context
from opentelemetry.instrumentation.requests import RequestsInstrumentor
from opentelemetry.trace.propagation.tracecontext import TraceContextTextMapPropagator
from testcontainers.community.postgres import PostgresContainer
from testcontainers.community.redis import RedisContainer
from testcontainers.core.container import DockerContainer
from testcontainers.core.image import DockerImage
from testcontainers.core.network import Network
from testcontainers.core.wait_strategies import HttpWaitStrategy, PortWaitStrategy

# A test's trace, when Quayside's live suite sets QUAYSIDE_TRACEPARENT: docker-py sends its requests
# with requests, whose OpenTelemetry instrumentation writes the span into each one's traceparent.
if os.environ.get("QUAYSIDE_TRACEPARENT"):
    RequestsInstrumentor().instrument()
    context.attach(TraceContextTextMapPropagator().extract({"traceparent": os.environ["QUAYSIDE_TRACEPARENT"]}))

results: list[tuple[str, bool, str]] = []


def check(name):
    def run(body):
        started = time.monotonic()
        try:
            detail = f"{body()} ({time.monotonic() - started:.1f}s)"
            results.append((name, True, detail))
            print(f"PASS {name}: {detail}", flush=True)
        except Exception as e:
            results.append((name, False, f"{type(e).__name__}: {e}"))
            print(f"FAIL {name}: {traceback.format_exc()}", flush=True)

    return run


def sh(container, *cmd):
    r = container.exec(list(cmd))
    return r.exit_code, r.output.decode()


print(f"DOCKER_HOST={os.environ.get('DOCKER_HOST', '')}")


@check("generic container, random port, HTTP wait")
def _():
    with DockerContainer("nginx:1.29-alpine").with_exposed_ports(80).waiting_for(HttpWaitStrategy(80)) as nginx:
        url = f"http://{nginx.get_container_host_ip()}:{nginx.get_exposed_port(80)}/"
        if "nginx" not in urllib.request.urlopen(url).read().decode():
            raise Exception("unexpected page")
        nginx.copy_into_container(b"copied-in", "/usr/share/nginx/html/tc.txt")
        served = urllib.request.urlopen(url + "tc.txt").read().decode()
        code, out = sh(nginx, "cat", "/usr/share/nginx/html/tc.txt")
        dest = pathlib.Path(tempfile.mkdtemp(prefix="tc-read-")) / "tc.txt"
        nginx.copy_from_container("/usr/share/nginx/html/tc.txt", dest)
        read = dest.read_text()
        stdout, stderr = nginx.get_logs()
        if served != "copied-in" or out != "copied-in" or code != 0 or read != "copied-in":
            raise Exception(f"copy/exec/read: '{served}' '{out}' {code} '{read}'")
        if b"GET /" not in stdout + stderr:
            raise Exception("no access log in logs")
        return f"{url} served, copy + exec + read + logs ok"


@check("Redis module")
def _():
    with RedisContainer("redis:8-alpine") as redis:
        client = redis.get_client()
        client.set("quayside", "hello")
        value = client.get("quayside")
        if value != b"hello":
            raise Exception(f"got {value}")
        return f"{redis.get_container_host_ip()}:{redis.get_exposed_port(6379)}"


@check("PostgreSQL module")
def _():
    with PostgresContainer("postgres:17-alpine", driver=None) as pg:
        with psycopg.connect(pg.get_connection_url()) as conn:
            conn.execute("create table t(x int)")
            conn.execute("insert into t values (42)")
            (x,) = conn.execute("select x from t").fetchone()
        if x != 42:
            raise Exception(f"got {x}")
        return "query ok"


@check("network with aliases")
def _():
    with Network() as network:
        web = DockerContainer("nginx:1.29-alpine").with_network(network).with_network_aliases("web").with_exposed_ports(80).waiting_for(PortWaitStrategy(80))
        with web, DockerContainer("alpine:3.21").with_network(network).with_command("sleep 300") as client:
            code, out = sh(client, "wget", "-qO-", "http://web/")
            if code != 0 or "nginx" not in out:
                raise Exception(f"wget {code}: {out}")
            return "client reached web by alias"


@check("bind mount from the host")
def _():
    folder = tempfile.mkdtemp(prefix="tc-bind-")
    pathlib.Path(folder, "hello.txt").write_text("from-host")
    with DockerContainer("alpine:3.21").with_volume_mapping(folder, "/data").with_command("sleep 300") as c:
        _, out = sh(c, "cat", "/data/hello.txt")
        if out.strip() != "from-host":
            raise Exception(f"read '{out}'")
        return "read the host's file"


@check("image from Dockerfile")
def _():
    folder = tempfile.mkdtemp(prefix="tc-build-")
    pathlib.Path(folder, "Dockerfile").write_text('FROM alpine:3.21\nRUN echo built-by-testcontainers-python > /built.txt\nCMD ["sleep", "300"]\n')
    with DockerImage(path=folder, tag="tc-lab/built-python:1") as image, DockerContainer(str(image)) as c:
        _, out = sh(c, "cat", "/built.txt")
        if out.strip() != "built-by-testcontainers-python":
            raise Exception(f"'{out}'")
        return "tc-lab/built-python:1"


@check("container reaches a port on the host")
def _():
    # Testcontainers for Python has no host port exposure, so this uses host.docker.internal.
    # Docker on Linux only reaches services bound to the bridge, not to 127.0.0.1.
    port = 18994

    class Hi(BaseHTTPRequestHandler):
        def do_GET(self):
            self.send_response(200)
            self.end_headers()
            self.wfile.write(b"host-says-hi")

        def log_message(self, *args):
            pass

    server = HTTPServer(("0.0.0.0" if sys.platform == "linux" else "127.0.0.1", port), Hi)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    try:
        with DockerContainer("alpine:3.21", extra_hosts={"host.docker.internal": "host-gateway"}).with_command("sleep 300") as c:
            code, out = sh(c, "wget", "-qO-", f"http://host.docker.internal:{port}/")
            if out.strip() != "host-says-hi":
                raise Exception(f"wget {code}: '{out}'")
            return "host.docker.internal answered"
    finally:
        server.shutdown()


print()
passed = sum(1 for _, ok, _ in results if ok)
print(f"{passed} of {len(results)} passed")
for name, ok, detail in results:
    print(f"  {'ok  ' if ok else 'FAIL'} {name}: {detail}")
sys.exit(0 if passed == len(results) else 1)
