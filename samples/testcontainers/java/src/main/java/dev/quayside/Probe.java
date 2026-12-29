package dev.quayside;

import io.opentelemetry.api.trace.propagation.W3CTraceContextPropagator;
import io.opentelemetry.context.Context;
import io.opentelemetry.context.propagation.TextMapGetter;
import java.util.Map;
import org.testcontainers.DockerClientFactory;

/**
 * Probe: connects to DOCKER_HOST the way Testcontainers for Java does, asks for the server's version
 * and prints it. Quayside's client matrix (src-tauri/src/dockerapi/clients.rs) runs it with each way
 * of writing a pipe's address, and with QUAYSIDE_TRACEPARENT set, as a test's trace would be, with
 * and without the OpenTelemetry Java agent, to see whether the requests carry it.
 */
public final class Probe {
    public static void main(String[] args) {
        int code;
        try (var ignored = testContext().makeCurrent()) {
            var version = DockerClientFactory.instance().client().versionCmd().exec();
            System.out.println("VERSION " + version.getVersion());
            code = 0;
        } catch (Throwable e) {
            Throwable cause = e;
            while (cause.getCause() != null) {
                cause = cause.getCause();
            }
            System.out.println("FAIL " + cause.getClass().getSimpleName() + ": " + cause.getMessage());
            code = 1;
        }
        System.exit(code);
    }

    /** The test's span, from QUAYSIDE_TRACEPARENT, or no trace at all without it. */
    static Context testContext() {
        var traceparent = System.getenv("QUAYSIDE_TRACEPARENT");
        if (traceparent == null || traceparent.isEmpty()) {
            return Context.root();
        }
        var getter = new TextMapGetter<Map<String, String>>() {
            @Override
            public Iterable<String> keys(Map<String, String> carrier) {
                return carrier.keySet();
            }

            @Override
            public String get(Map<String, String> carrier, String key) {
                return carrier == null ? null : carrier.get(key);
            }
        };
        return W3CTraceContextPropagator.getInstance().extract(Context.root(), Map.of("traceparent", traceparent), getter);
    }
}
