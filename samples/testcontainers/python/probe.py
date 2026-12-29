"""Probe: connects to DOCKER_HOST the way Testcontainers for Python does, asks for the server's
version and prints it. Quayside's client matrix (src-tauri/src/dockerapi/clients.rs) runs it with
each way of writing a pipe's address, and with QUAYSIDE_TRACEPARENT set, as a test's trace would
be, to see whether the requests carry it."""

import os
import sys

from opentelemetry import context
from opentelemetry.instrumentation.requests import RequestsInstrumentor
from opentelemetry.trace.propagation.tracecontext import TraceContextTextMapPropagator
from testcontainers.core.docker_client import DockerClient

# docker-py sends its requests with requests, so OpenTelemetry's instrumentation for it writes the
# test's span into each one's traceparent.
parent = os.environ.get("QUAYSIDE_TRACEPARENT")
if parent:
    RequestsInstrumentor().instrument()
    context.attach(TraceContextTextMapPropagator().extract({"traceparent": parent}))

try:
    version = DockerClient().client.version()
    print(f"VERSION {version.get('Version')}")
except Exception as e:  # noqa: BLE001 - any failure means the address didn't work
    print(f"FAIL {type(e).__name__}: {e}")
    sys.exit(1)
