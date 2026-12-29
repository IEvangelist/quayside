// Probe: connects to DOCKER_HOST the way Testcontainers for Node.js does and prints what the engine
// calls its operating system. Quayside's client matrix (src-tauri/src/dockerapi/clients.rs) runs it
// with each way of writing a pipe's address, and with QUAYSIDE_TRACEPARENT set, as a test's trace
// would be, to see whether the requests carry it.
import { context } from "@opentelemetry/api";
import { testContext } from "./tracing.ts";
import { getContainerRuntimeClient } from "testcontainers";

try {
  const client = await context.with(testContext(), () => getContainerRuntimeClient());
  console.log(`VERSION ${client.info.containerRuntime.operatingSystem}`);
} catch (e) {
  console.log(`FAIL ${(e as Error).message}`);
  process.exit(1);
}
