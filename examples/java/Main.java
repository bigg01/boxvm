// Uses the HTTP API with the standard library only. Needs Java 17 or later.
//
//   BOXVM_TOKEN=... boxvm serve
//   BOXVM_TOKEN=... java examples/java/Main.java
import java.io.IOException;
import java.net.URI;
import java.net.URLEncoder;
import java.net.http.HttpClient;
import java.net.http.HttpRequest;
import java.net.http.HttpRequest.BodyPublishers;
import java.net.http.HttpResponse.BodyHandlers;
import java.nio.charset.StandardCharsets;

public class Main {
    static final HttpClient HTTP = HttpClient.newHttpClient();
    static final String URL = System.getenv().getOrDefault("BOXVM_URL", "http://127.0.0.1:7777");

    static String call(String method, String path, String body) throws IOException, InterruptedException {
        var request = HttpRequest.newBuilder(URI.create(URL + "/api" + path))
                .header("Authorization", "Bearer " + System.getenv("BOXVM_TOKEN"))
                .header("Content-Type", "application/json")
                .method(method, body == null ? BodyPublishers.noBody() : BodyPublishers.ofString(body))
                .build();
        var response = HTTP.send(request, BodyHandlers.ofString());
        if (response.statusCode() >= 300) {
            throw new IOException(method + " " + path + ": " + response.body());
        }
        return response.body();
    }

    // Java has no JSON library built in. Use Jackson or Gson in a real project;
    // here the replies are printed as they are.
    static String quote(String text) {
        var out = new StringBuilder("\"");
        for (char c : text.toCharArray()) {
            if (c == '"' || c == '\\') out.append('\\').append(c);
            else if (c < ' ') out.append(String.format("\\u%04x", (int) c));
            else out.append(c);
        }
        return out.append('"').toString();
    }

    static String run(String sandbox, String command) throws IOException, InterruptedException {
        return call("POST", sandbox + "/exec", "{\"command\": [\"sh\", \"-c\", " + quote(command) + "]}");
    }

    public static void main(String[] args) throws Exception {
        var name = "java-example-" + ProcessHandle.current().pid();
        var sandbox = "/sandboxes/" + name;
        call("POST", "/sandboxes", """
                {"name": %s, "image": "docker.io/library/alpine:3.22", "memory": "512M", "allow": ["example.com:443"]}
                """.formatted(quote(name)));
        try {
            var path = URLEncoder.encode("/work/hello.sh", StandardCharsets.UTF_8);
            call("PUT", sandbox + "/files?path=" + path, "echo Hello from $(uname -sr)\n");
            System.out.println(run(sandbox, "sh /work/hello.sh"));

            run(sandbox, "wget -T5 -qO- https://example.com; wget -T5 -qO- https://example.org");
            System.out.println(call("GET", sandbox + "/net/log", null));
        } finally {
            call("DELETE", sandbox, null);
        }
    }
}
