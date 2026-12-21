package dev.quayside;

import com.sun.net.httpserver.HttpServer;
import java.io.IOException;
import java.net.InetSocketAddress;
import java.net.URI;
import java.net.http.HttpClient;
import java.net.http.HttpRequest;
import java.net.http.HttpResponse;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.sql.DriverManager;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.Callable;
import org.testcontainers.Testcontainers;
import org.testcontainers.containers.BindMode;
import org.testcontainers.containers.GenericContainer;
import org.testcontainers.containers.Network;
import org.testcontainers.containers.wait.strategy.Wait;
import org.testcontainers.images.builder.ImageFromDockerfile;
import org.testcontainers.images.builder.Transferable;
import org.testcontainers.postgresql.PostgreSQLContainer;
import redis.clients.jedis.Jedis;

/** Testcontainers for Java against Quayside's Docker API; see ../README.md. */
public class Main {
    record Result(String name, boolean ok, String detail) {}

    static final List<Result> results = new ArrayList<>();
    static final HttpClient http = HttpClient.newHttpClient();

    static void check(String name, Callable<String> body) {
        long started = System.nanoTime();
        try {
            String detail = String.format("%s (%.1fs)", body.call(), (System.nanoTime() - started) / 1e9);
            results.add(new Result(name, true, detail));
            System.out.println("PASS " + name + ": " + detail);
        } catch (Throwable e) {
            results.add(new Result(name, false, e.getClass().getSimpleName() + ": " + e.getMessage()));
            System.out.println("FAIL " + name + ":");
            e.printStackTrace(System.out);
        }
    }

    static String get(String url) throws IOException, InterruptedException {
        return http.send(HttpRequest.newBuilder(URI.create(url)).build(), HttpResponse.BodyHandlers.ofString()).body();
    }

    public static void main(String[] args) throws Exception {
        System.out.println("DOCKER_HOST=" + System.getenv().getOrDefault("DOCKER_HOST", ""));

        check("generic container, random port, HTTP wait", () -> {
            try (var nginx = new GenericContainer<>("nginx:1.29-alpine").withExposedPorts(80).waitingFor(Wait.forHttp("/").forPort(80))) {
                nginx.start();
                String url = "http://" + nginx.getHost() + ":" + nginx.getMappedPort(80) + "/";
                if (!get(url).contains("nginx")) throw new Exception("unexpected page");
                nginx.copyFileToContainer(Transferable.of("copied-in"), "/usr/share/nginx/html/tc.txt");
                String served = get(url + "tc.txt");
                var exec = nginx.execInContainer("cat", "/usr/share/nginx/html/tc.txt");
                String read = nginx.copyFileFromContainer("/usr/share/nginx/html/tc.txt", in -> new String(in.readAllBytes(), StandardCharsets.UTF_8));
                if (!served.equals("copied-in") || !exec.getStdout().equals("copied-in") || exec.getExitCode() != 0 || !read.equals("copied-in"))
                    throw new Exception("copy/exec/read: '" + served + "' '" + exec.getStdout() + "' " + exec.getExitCode() + " '" + read + "'");
                if (!nginx.getLogs().contains("GET /")) throw new Exception("no access log in logs");
                return url + " served, copy + exec + read + logs ok";
            }
        });

        // Testcontainers for Java has no Redis module of its own, so this is a generic container.
        check("Redis", () -> {
            try (var redis = new GenericContainer<>("redis:8-alpine").withExposedPorts(6379)) {
                redis.start();
                try (var jedis = new Jedis(redis.getHost(), redis.getMappedPort(6379))) {
                    jedis.set("quayside", "hello");
                    String value = jedis.get("quayside");
                    if (!"hello".equals(value)) throw new Exception("got " + value);
                }
                return redis.getHost() + ":" + redis.getMappedPort(6379);
            }
        });

        check("PostgreSQL module", () -> {
            try (var pg = new PostgreSQLContainer("postgres:17-alpine")) {
                pg.start();
                try (var conn = DriverManager.getConnection(pg.getJdbcUrl(), pg.getUsername(), pg.getPassword()); var st = conn.createStatement()) {
                    st.execute("create table t(x int)");
                    st.execute("insert into t values (42)");
                    var rs = st.executeQuery("select x from t");
                    rs.next();
                    if (rs.getInt(1) != 42) throw new Exception("got " + rs.getInt(1));
                }
                return "query ok";
            }
        });

        check("network with aliases", () -> {
            try (var network = Network.newNetwork();
                    var web = new GenericContainer<>("nginx:1.29-alpine").withNetwork(network).withNetworkAliases("web").withExposedPorts(80);
                    var client = new GenericContainer<>("alpine:3.21").withNetwork(network).withCommand("sleep", "300")) {
                web.start();
                client.start();
                var r = client.execInContainer("wget", "-qO-", "http://web/");
                if (r.getExitCode() != 0 || !r.getStdout().contains("nginx")) throw new Exception("wget " + r.getExitCode() + ": " + r.getStderr());
                return "client reached web by alias";
            }
        });

        check("bind mount from the host", () -> {
            Path dir = Files.createTempDirectory("tc-bind-");
            Files.writeString(dir.resolve("hello.txt"), "from-host");
            try (var c = new GenericContainer<>("alpine:3.21").withFileSystemBind(dir.toString(), "/data", BindMode.READ_ONLY).withCommand("sleep", "300")) {
                c.start();
                var r = c.execInContainer("cat", "/data/hello.txt");
                if (!r.getStdout().strip().equals("from-host")) throw new Exception("read '" + r.getStdout() + "' " + r.getStderr());
                return "read the host's file";
            }
        });

        check("image from Dockerfile", () -> {
            Path dir = Files.createTempDirectory("tc-build-");
            Path dockerfile = dir.resolve("Dockerfile");
            Files.writeString(dockerfile, "FROM alpine:3.21\nRUN echo built-by-testcontainers-java > /built.txt\nCMD [\"sleep\", \"300\"]\n");
            var image = new ImageFromDockerfile("tc-lab/built-java", true).withDockerfile(dockerfile);
            try (var c = new GenericContainer<>(image)) {
                c.start();
                var r = c.execInContainer("cat", "/built.txt");
                if (!r.getStdout().strip().equals("built-by-testcontainers-java")) throw new Exception("'" + r.getStdout() + "'");
                return c.getDockerImageName();
            }
        });

        check("container reaches a port on the host", () -> {
            int port = 18993;
            var server = HttpServer.create(new InetSocketAddress("127.0.0.1", port), 0);
            server.createContext("/", exchange -> {
                byte[] body = "host-says-hi".getBytes(StandardCharsets.UTF_8);
                exchange.sendResponseHeaders(200, body.length);
                exchange.getResponseBody().write(body);
                exchange.close();
            });
            server.start();
            try {
                Testcontainers.exposeHostPorts(port);
                try (var c = new GenericContainer<>("alpine:3.21").withAccessToHost(true).withCommand("sleep", "300")) {
                    c.start();
                    var r = c.execInContainer("wget", "-qO-", "http://host.testcontainers.internal:" + port + "/");
                    if (!r.getStdout().strip().equals("host-says-hi")) throw new Exception("wget " + r.getExitCode() + ": '" + r.getStdout() + "' " + r.getStderr());
                    return "host.testcontainers.internal answered";
                }
            } finally {
                server.stop(0);
            }
        });

        long passed = results.stream().filter(Result::ok).count();
        System.out.println();
        System.out.println(passed + " of " + results.size() + " passed");
        for (var r : results) System.out.println("  " + (r.ok() ? "ok  " : "FAIL") + " " + r.name() + ": " + r.detail());
        System.exit(passed == results.size() ? 0 : 1);
    }
}
