// A test's trace, as an OpenTelemetry setup carries it: W3C trace context on each request
// Testcontainers sends, through OpenTelemetry's instrumentation for Node.js's http module, which
// dockerode uses. Import it before testcontainers, so the instrumentation is in place when dockerode
// loads http.
import { context, propagation, ROOT_CONTEXT, type Context } from "@opentelemetry/api";
import { AsyncLocalStorageContextManager } from "@opentelemetry/context-async-hooks";
import { W3CTraceContextPropagator } from "@opentelemetry/core";
import { registerInstrumentations } from "@opentelemetry/instrumentation";
import { HttpInstrumentation } from "@opentelemetry/instrumentation-http";

propagation.setGlobalPropagator(new W3CTraceContextPropagator());
context.setGlobalContextManager(new AsyncLocalStorageContextManager().enable());
registerInstrumentations({ instrumentations: [new HttpInstrumentation()] });

/** The test's span, from QUAYSIDE_TRACEPARENT, or no trace at all without it. */
export function testContext(): Context {
  const traceparent = process.env.QUAYSIDE_TRACEPARENT;
  return traceparent ? propagation.extract(ROOT_CONTEXT, { traceparent }) : ROOT_CONTEXT;
}
