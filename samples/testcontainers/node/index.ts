// First, so OpenTelemetry's instrumentation is in place when dockerode loads http.
import { context } from "@opentelemetry/api";
import { testContext } from "./tracing.ts";
import { mkdtempSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { PostgreSqlContainer } from "@testcontainers/postgresql";
import { RedisContainer } from "@testcontainers/redis";
import pg from "pg";
import { createClient } from "redis";
import { GenericContainer, Network, TestContainers, Wait } from "testcontainers";

const results: { name: string; ok: boolean; detail: string }[] = [];

async function check(name: string, body: () => Promise<string>) {
  const started = Date.now();
  try {
    // In the test's trace when Quayside's live suite sets QUAYSIDE_TRACEPARENT.
    const detail = `${await context.with(testContext(), body)} (${((Date.now() - started) / 1000).toFixed(1)}s)`;
    results.push({ name, ok: true, detail });
    console.log(`PASS ${name}: ${detail}`);
  } catch (e) {
    results.push({ name, ok: false, detail: e instanceof Error ? `${e.name}: ${e.message}` : String(e) });
    console.log(`FAIL ${name}: ${e instanceof Error ? e.stack : e}`);
  }
}

const tempDir = (prefix: string) => mkdtempSync(join(tmpdir(), prefix));

console.log(`DOCKER_HOST=${process.env.DOCKER_HOST ?? ""}`);

await check("generic container, random port, HTTP wait", async () => {
  const nginx = await new GenericContainer("nginx:1.29-alpine").withExposedPorts(80).withWaitStrategy(Wait.forHttp("/", 80)).start();
  try {
    const url = `http://${nginx.getHost()}:${nginx.getMappedPort(80)}/`;
    if (!(await (await fetch(url)).text()).includes("nginx")) throw new Error("unexpected page");
    await nginx.copyContentToContainer([{ content: "copied-in", target: "/usr/share/nginx/html/tc.txt" }]);
    const served = await (await fetch(url + "tc.txt")).text();
    const exec = await nginx.exec(["cat", "/usr/share/nginx/html/tc.txt"]);
    let logs = "";
    const stream = await nginx.logs();
    stream.on("data", (line) => (logs += line));
    await new Promise((resolve) => setTimeout(resolve, 1000));
    stream.destroy();
    if (served !== "copied-in" || exec.stdout !== "copied-in" || exec.exitCode !== 0) throw new Error(`copy/exec: '${served}' '${exec.stdout}' ${exec.exitCode}`);
    if (!logs.includes("GET /")) throw new Error("no access log in logs");
    return `${url} served, copy + exec + logs ok`;
  } finally {
    await nginx.stop();
  }
});

await check("Redis module", async () => {
  const redis = await new RedisContainer("redis:8-alpine").start();
  try {
    const client = createClient({ url: redis.getConnectionUrl() });
    await client.connect();
    await client.set("quayside", "hello");
    const value = await client.get("quayside");
    client.destroy();
    if (value !== "hello") throw new Error(`got ${value}`);
    return redis.getConnectionUrl();
  } finally {
    await redis.stop();
  }
});

await check("PostgreSQL module", async () => {
  const postgres = await new PostgreSqlContainer("postgres:17-alpine").start();
  try {
    const client = new pg.Client({ connectionString: postgres.getConnectionUri() });
    await client.connect();
    await client.query("create table t(x int)");
    await client.query("insert into t values (42)");
    const { rows } = await client.query("select x from t");
    await client.end();
    if (rows[0]?.x !== 42) throw new Error(`got ${JSON.stringify(rows)}`);
    return "query ok";
  } finally {
    await postgres.stop();
  }
});

await check("network with aliases", async () => {
  const network = await new Network().start();
  const web = await new GenericContainer("nginx:1.29-alpine").withNetwork(network).withNetworkAliases("web").withExposedPorts(80).start();
  const client = await new GenericContainer("alpine:3.21").withNetwork(network).withCommand(["sleep", "300"]).start();
  try {
    const r = await client.exec(["wget", "-qO-", "http://web/"]);
    if (r.exitCode !== 0 || !r.stdout.includes("nginx")) throw new Error(`wget ${r.exitCode}: ${r.stderr}`);
    return "client reached web by alias";
  } finally {
    await client.stop();
    await web.stop();
    await network.stop();
  }
});

await check("bind mount from the host", async () => {
  const dir = tempDir("tc-bind-");
  writeFileSync(join(dir, "hello.txt"), "from-host");
  const c = await new GenericContainer("alpine:3.21").withBindMounts([{ source: dir, target: "/data" }]).withCommand(["sleep", "300"]).start();
  try {
    const r = await c.exec(["cat", "/data/hello.txt"]);
    if (r.stdout.trim() !== "from-host") throw new Error(`read '${r.stdout}' ${r.stderr}`);
    return "read the host's file";
  } finally {
    await c.stop();
  }
});

await check("image from Dockerfile", async () => {
  const dir = tempDir("tc-build-");
  writeFileSync(join(dir, "Dockerfile"), 'FROM alpine:3.21\nRUN echo built-by-testcontainers-node > /built.txt\nCMD ["sleep", "300"]\n');
  const image = await GenericContainer.fromDockerfile(dir).build("tc-lab/built-node:1", { deleteOnExit: true });
  const c = await image.start();
  try {
    const r = await c.exec(["cat", "/built.txt"]);
    if (r.stdout.trim() !== "built-by-testcontainers-node") throw new Error(`'${r.stdout}'`);
    return "tc-lab/built-node:1";
  } finally {
    await c.stop();
  }
});

await check("container reaches a port on the host", async () => {
  const port = 18996;
  const server = createServer((_, res) => res.end("host-says-hi"));
  await new Promise<void>((resolve) => server.listen(port, "127.0.0.1", resolve));
  try {
    await TestContainers.exposeHostPorts(port);
    const c = await new GenericContainer("alpine:3.21").withCommand(["sleep", "300"]).start();
    try {
      const r = await c.exec(["wget", "-qO-", `http://host.testcontainers.internal:${port}/`]);
      if (r.stdout.trim() !== "host-says-hi") throw new Error(`wget ${r.exitCode}: '${r.stdout}' ${r.stderr}`);
      return "host.testcontainers.internal answered";
    } finally {
      await c.stop();
    }
  } finally {
    server.close();
  }
});

console.log();
console.log(`${results.filter((r) => r.ok).length} of ${results.length} passed`);
for (const r of results) console.log(`  ${r.ok ? "ok  " : "FAIL"} ${r.name}: ${r.detail}`);
process.exit(results.every((r) => r.ok) ? 0 : 1);
