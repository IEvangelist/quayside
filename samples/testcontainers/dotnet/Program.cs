using System.Diagnostics;
using System.Net;
using System.Text;
using DotNet.Testcontainers.Builders;
using DotNet.Testcontainers.Configurations;
using DotNet.Testcontainers.Containers;
using Npgsql;
using StackExchange.Redis;
using Testcontainers.PostgreSql;
using Testcontainers.Redis;

// `dotnet run -- probe`: connects to DOCKER_HOST the way Testcontainers for .NET does, asks for the
// server's version and prints it. Quayside's client matrix (src-tauri/src/dockerapi/clients.rs) runs
// it with each way of writing a pipe's address, and with QUAYSIDE_TRACEPARENT set, as a test's trace
// would be, to see whether the requests carry it. `probe handler` connects through TraceContext,
// below, which adds the trace itself.
if (args is ["probe", .. var options])
{
    using var test = Environment.GetEnvironmentVariable("QUAYSIDE_TRACEPARENT") is { Length: > 0 } parent
        ? new Activity("probe").SetParentId(parent).Start()
        : null;
    try
    {
        var endpoint = TestcontainersSettings.OS.DockerEndpointAuthConfig ?? throw new Exception("Testcontainers found no Docker endpoint");
        if (options is ["handler"]) endpoint = new DockerEndpointAuthenticationConfiguration(endpoint.Endpoint, new TraceContext(endpoint.AuthProvider));
        using var docker = endpoint.GetDockerClientBuilder(Guid.NewGuid()).Build();
        var version = await docker.System.GetVersionAsync();
        Console.WriteLine($"VERSION {version.Version}");
        return 0;
    }
    catch (Exception e)
    {
        var cause = e;
        while (cause.InnerException is { } inner) cause = inner;
        Console.WriteLine($"FAIL {cause.GetType().Name}: {cause.Message}");
        return 1;
    }
}

var results = new List<(string Name, bool Ok, string Detail)>();

async Task Check(string name, Func<Task<string>> body)
{
    var sw = Stopwatch.StartNew();
    try
    {
        var detail = await body();
        results.Add((name, true, $"{detail} ({sw.Elapsed.TotalSeconds:0.0}s)"));
        Console.WriteLine($"PASS {name}: {detail} ({sw.Elapsed.TotalSeconds:0.0}s)");
    }
    catch (Exception e)
    {
        results.Add((name, false, e.GetType().Name + ": " + e.Message));
        Console.WriteLine($"FAIL {name}: {e}");
    }
}

Console.WriteLine($"DOCKER_HOST={Environment.GetEnvironmentVariable("DOCKER_HOST")}");

// The test's trace, when Quayside's live suite sets QUAYSIDE_TRACEPARENT, as a test framework's
// OpenTelemetry setup would start one.
using var tests = Environment.GetEnvironmentVariable("QUAYSIDE_TRACEPARENT") is { Length: > 0 } traceparent
    ? new Activity("tests").SetParentId(traceparent).Start()
    : null;

// TraceContext, below, puts the trace on every request Testcontainers sends. Testcontainers for .NET
// keeps one Docker client for each endpoint, made the first time anything needs one, and the first
// builder makes it from TestcontainersSettings.OS. So the handler goes there, before any builder: a
// builder's own WithDockerEndpoint is ignored once a client for its endpoint exists.
if (TestcontainersSettings.OS.DockerEndpointAuthConfig is { } found)
{
    var traced = new DockerEndpointAuthenticationConfiguration(found.Endpoint, new TraceContext(found.AuthProvider));
    TestcontainersSettings.OS = OperatingSystem.IsWindows() ? new Windows(traced) : new Unix(traced);
}

await Check("generic container, random port, HTTP wait", async () =>
{
    await using var nginx = new ContainerBuilder("nginx:1.29-alpine")
        .WithPortBinding(80, true)
        .WithWaitStrategy(Wait.ForUnixContainer().UntilHttpRequestIsSucceeded(r => r.ForPort(80)))
        .Build();
    await nginx.StartAsync();
    var url = $"http://{nginx.Hostname}:{nginx.GetMappedPublicPort(80)}/";
    var body = await new HttpClient().GetStringAsync(url);
    if (!body.Contains("nginx")) throw new Exception("unexpected page");

    await nginx.CopyAsync(Encoding.UTF8.GetBytes("copied-in"), "/usr/share/nginx/html/tc.txt");
    var served = await new HttpClient().GetStringAsync(url + "tc.txt");
    var exec = await nginx.ExecAsync(["cat", "/usr/share/nginx/html/tc.txt"]);
    var read = Encoding.UTF8.GetString(await nginx.ReadFileAsync("/usr/share/nginx/html/tc.txt"));
    var (stdout, stderr) = await nginx.GetLogsAsync();
    if (served != "copied-in" || exec.Stdout != "copied-in" || exec.ExitCode != 0 || read != "copied-in") throw new Exception($"copy/exec/read: '{served}' '{exec.Stdout}' {exec.ExitCode} '{read}'");
    if (!(stdout + stderr).Contains("GET /")) throw new Exception("no access log in logs");
    return $"{url} served, copy + exec + read + logs ok";
});

await Check("Redis module", async () =>
{
    await using var redis = new RedisBuilder("redis:8-alpine").Build();
    await redis.StartAsync();
    using var mux = await ConnectionMultiplexer.ConnectAsync(redis.GetConnectionString());
    var db = mux.GetDatabase();
    await db.StringSetAsync("quayside", "hello");
    var value = await db.StringGetAsync("quayside");
    if (value != "hello") throw new Exception($"got {value}");
    return redis.GetConnectionString();
});

await Check("PostgreSQL module", async () =>
{
    await using var pg = new PostgreSqlBuilder("postgres:17-alpine").Build();
    await pg.StartAsync();
    await using var conn = new NpgsqlConnection(pg.GetConnectionString());
    await conn.OpenAsync();
    await using var cmd = new NpgsqlCommand("create table t(x int); insert into t values (42); select x from t", conn);
    var x = await cmd.ExecuteScalarAsync();
    if (x is not 42) throw new Exception($"got {x}");
    var script = await pg.ExecScriptAsync("select 1");
    if (script.ExitCode != 0) throw new Exception("ExecScriptAsync: " + script.Stderr);
    return "query and ExecScriptAsync ok";
});

await Check("network with aliases", async () =>
{
    await using var network = new NetworkBuilder().Build();
    await network.CreateAsync();
    await using var web = new ContainerBuilder("nginx:1.29-alpine")
        .WithNetwork(network)
        .WithNetworkAliases("web")
        .WithWaitStrategy(Wait.ForUnixContainer().UntilInternalTcpPortIsAvailable(80))
        .Build();
    await using var client = new ContainerBuilder("alpine:3.21")
        .WithNetwork(network)
        .WithCommand("sleep", "300")
        .Build();
    await web.StartAsync();
    await client.StartAsync();
    var r = await client.ExecAsync(["wget", "-qO-", "http://web/"]);
    if (r.ExitCode != 0 || !r.Stdout.Contains("nginx")) throw new Exception($"wget {r.ExitCode}: {r.Stderr}");
    return "client reached web by alias";
});

await Check("bind mount from the host", async () =>
{
    var dir = Path.Combine(Path.GetTempPath(), "tc-bind-" + Guid.NewGuid().ToString("n")[..8]);
    Directory.CreateDirectory(dir);
    await File.WriteAllTextAsync(Path.Combine(dir, "hello.txt"), "from-host");
    await using var c = new ContainerBuilder("alpine:3.21")
        .WithBindMount(dir, "/data")
        .WithCommand("sleep", "300")
        .Build();
    await c.StartAsync();
    var r = await c.ExecAsync(["cat", "/data/hello.txt"]);
    if (r.Stdout.Trim() != "from-host") throw new Exception($"read '{r.Stdout}' {r.Stderr}");
    return "read the host's file";
});

await Check("image from Dockerfile", async () =>
{
    var dir = Path.Combine(Path.GetTempPath(), "tc-build-" + Guid.NewGuid().ToString("n")[..8]);
    Directory.CreateDirectory(dir);
    await File.WriteAllTextAsync(Path.Combine(dir, "Dockerfile"), "FROM alpine:3.21\nRUN echo built-by-testcontainers > /built.txt\nCMD [\"sleep\", \"300\"]\n");
    var image = new ImageFromDockerfileBuilder().WithDockerfileDirectory(dir).WithDockerfile("Dockerfile").WithName("tc-lab/built:1").WithCleanUp(true).Build();
    await image.CreateAsync();
    await using var c = new ContainerBuilder(image).Build();
    await c.StartAsync();
    var r = await c.ExecAsync(["cat", "/built.txt"]);
    if (r.Stdout.Trim() != "built-by-testcontainers") throw new Exception($"'{r.Stdout}'");
    return image.FullName;
});

await Check("container reaches a port on the host", async () =>
{
    var port = 18997;
    var listener = new System.Net.Sockets.TcpListener(IPAddress.Loopback, port);
    listener.Start();
    _ = Task.Run(async () =>
    {
        using var client = await listener.AcceptTcpClientAsync();
        var stream = client.GetStream();
        await stream.ReadAsync(new byte[4096]);
        var reply = Encoding.ASCII.GetBytes("HTTP/1.1 200 OK\r\nContent-Length: 12\r\nConnection: close\r\n\r\nhost-says-hi");
        await stream.WriteAsync(reply);
    });
    await TestcontainersSettings.ExposeHostPortsAsync((ushort)port);
    await using var c = new ContainerBuilder("alpine:3.21").WithCommand("sleep", "300").Build();
    await c.StartAsync();
    var r = await c.ExecAsync(["wget", "-qO-", $"http://host.testcontainers.internal:{port}/"]);
    listener.Stop();
    if (r.Stdout.Trim() != "host-says-hi") throw new Exception($"wget {r.ExitCode}: '{r.Stdout}' {r.Stderr}");
    return "host.testcontainers.internal answered";
});

Console.WriteLine();
Console.WriteLine($"{results.Count(r => r.Ok)} of {results.Count} passed");
foreach (var r in results) Console.WriteLine($"  {(r.Ok ? "ok  " : "FAIL")} {r.Name}: {r.Detail}");
return results.All(r => r.Ok) ? 0 : 1;

/// <summary>
/// Adds the current <see cref="Activity"/>'s W3C trace context to each request. Testcontainers for
/// .NET's Docker client sends its requests over the pipe or socket with a handler of its own, which
/// .NET's own propagation never sees, so a test's trace reaches the engine only through a handler
/// like this. Set it on the endpoint every builder starts from, before the first builder:
/// <c>TestcontainersSettings.OS = new Unix(new DockerEndpointAuthenticationConfiguration(found.Endpoint, new TraceContext(found.AuthProvider)))</c>,
/// or <c>new Windows(…)</c> on Windows. It keeps what the endpoint had, such as TLS.
/// </summary>
sealed class TraceContext(Docker.DotNet.Handler.Abstractions.IAuthProvider? inner = null) : Docker.DotNet.Handler.Abstractions.IAuthProvider
{
    public bool TlsEnabled => inner?.TlsEnabled ?? false;

    public HttpMessageHandler ConfigureHandler(HttpMessageHandler handler) =>
        new Propagating { InnerHandler = inner?.ConfigureHandler(handler) ?? handler };

    sealed class Propagating : DelegatingHandler
    {
        protected override Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken cancellationToken)
        {
            DistributedContextPropagator.Current.Inject(Activity.Current, request, static (carrier, name, value) => ((HttpRequestMessage)carrier!).Headers.TryAddWithoutValidation(name, value));
            return base.SendAsync(request, cancellationToken);
        }
    }
}
