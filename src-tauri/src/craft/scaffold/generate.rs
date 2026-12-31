//! The files Containerize a Folder writes: a multi-stage Dockerfile, a `.dockerignore` and a
//! `compose.yaml`, from what `detect` found and what the user chose. Each Dockerfile is written to
//! pass Quayside's own checks (`craft::rules`): a version tag on every base, dependency manifests
//! copied and installed before the code, BuildKit cache mounts for package downloads, no compilers
//! in the final image, a non-root user, exec-form commands, and a health check where the final
//! image has something to run one with. Tests hold every stack and base to that.

use super::detect::{App, JavaBuild, NodeKind, NodePm, Project, PyKind, PyTool, RubyKind, Stack};

/// nginx's stable line, for the unprivileged image that serves built front ends.
pub const NGINX: &str = "1.30";
pub const ALPINE: &str = "3.25";
/// The uv release whose binary is copied into Python images.
pub const UV: &str = "0.9";
/// The newest Go release. go.mod's `go` line is the oldest Go that builds the module, so the build
/// uses this one unless go.mod asks for a newer one.
pub const GO: &str = "1.27";

/// The newer of two dotted versions, such as `1.24` and `1.27`.
pub fn newer<'a>(a: &'a str, b: &'a str) -> &'a str {
    let parts = |v: &str| v.split('.').map(|n| n.parse::<u32>().unwrap_or(0)).collect::<Vec<u32>>();
    if parts(a) >= parts(b) { a } else { b }
}

/// A base the final image can start from.
#[derive(serde::Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Base {
    pub id: &'static str,
    pub label: &'static str,
    /// The image the final stage starts from.
    pub image: String,
    /// What choosing it means, in a sentence.
    pub detail: &'static str,
}

fn base(id: &'static str, label: &'static str, image: String, detail: &'static str) -> Base {
    Base { id, label, image, detail }
}

/// The bases a project's final image can use, the recommended one first.
pub fn bases(p: &Project) -> Vec<Base> {
    let v = p.version.value.as_str();
    match &p.app {
        App::Node(app) => match app.kind {
            NodeKind::Static { .. } => vec![base(
                "nginx",
                "nginx (unprivileged)",
                format!("nginxinc/nginx-unprivileged:{NGINX}-alpine"),
                "Serves the built files with nginx as a non-root user, on port 8080.",
            )],
            _ if matches!(app.pm, NodePm::Bun) => vec![
                base("slim", "Debian slim", "oven/bun:1-slim".into(), "Bun's own image on Debian, with glibc."),
                base("alpine", "Alpine", "oven/bun:1-alpine".into(), "Smaller, with musl libc; native modules built for glibc won't load."),
            ],
            _ => vec![
                base("slim", "Debian slim", format!("node:{v}-slim"), "Debian with glibc and few packages: works with most native modules."),
                base("alpine", "Alpine", format!("node:{v}-alpine"), "Smaller, with musl libc; native modules built for glibc won't load."),
            ],
        },
        App::Python(_) => vec![
            base("slim", "Debian slim", format!("python:{v}-slim"), "Debian with glibc: wheels from PyPI install without compiling."),
            base("alpine", "Alpine", format!("python:{v}-alpine"), "Smaller, with musl libc; packages without musl wheels compile from source."),
        ],
        App::Go(_) => vec![
            base(
                "distroless",
                "Distroless",
                "gcr.io/distroless/static-debian13:nonroot".into(),
                "Only the program, CA certificates and time zones, as a non-root user. No shell, so no health check.",
            ),
            base("alpine", "Alpine", format!("alpine:{ALPINE}"), "A small image with a shell, for docker exec and a health check."),
        ],
        App::Dotnet(app) => {
            let repo = if app.web { "aspnet" } else { "runtime" };
            vec![
                base("debian", "Debian", format!("mcr.microsoft.com/dotnet/{repo}:{v}"), "Microsoft's default runtime image."),
                base("alpine", "Alpine", format!("mcr.microsoft.com/dotnet/{repo}:{v}-alpine"), "Smaller, with musl libc."),
                base(
                    "chiseled",
                    "Chiseled",
                    format!("mcr.microsoft.com/dotnet/{repo}:{v}-noble-chiseled"),
                    "Ubuntu with only what .NET needs: no shell or package manager.",
                ),
            ]
        }
        App::Java(_) => vec![
            base("jre", "Eclipse Temurin JRE", format!("eclipse-temurin:{v}-jre"), "Ubuntu with the Java runtime only; the JDK stays in the build stage."),
            base("alpine", "Alpine JRE", format!("eclipse-temurin:{v}-jre-alpine"), "Smaller, with musl libc."),
        ],
        App::Rust(_) => vec![
            base("debian", "Debian slim", "debian:13-slim".into(), "Debian with glibc and OpenSSL, so the binary finds the libraries it links to."),
            base(
                "distroless",
                "Distroless",
                "gcr.io/distroless/cc-debian13:nonroot".into(),
                "Only glibc, OpenSSL and CA certificates, as a non-root user. No shell.",
            ),
        ],
        App::Php(_) => vec![base("apache", "Apache", format!("php:{v}-apache"), "PHP's official image with Apache, as www-data on port 8080.")],
        App::Ruby(_) => vec![
            base("slim", "Debian slim", format!("ruby:{v}-slim"), "Debian with glibc: most gems install without trouble."),
            base("alpine", "Alpine", format!("ruby:{v}-alpine"), "Smaller, with musl libc; some native gems need extra packages."),
        ],
    }
}

/// A Dockerfile, line by line.
#[derive(Default)]
struct Df(Vec<String>);

impl Df {
    fn line(&mut self, text: impl Into<String>) -> &mut Self {
        self.0.push(text.into());
        self
    }

    fn blank(&mut self) -> &mut Self {
        if self.0.last().is_some_and(|l| !l.is_empty()) {
            self.0.push(String::new());
        }
        self
    }

    /// `RUN` with cache mounts and commands joined by `&&`, one per line.
    fn run(&mut self, mounts: &[&str], commands: &[String]) -> &mut Self {
        let mut first = String::from("RUN");
        for m in mounts {
            first.push_str(&format!(" --mount=type=cache,target={m}"));
        }
        let mut rest = commands.iter();
        if mounts.is_empty()
            && let Some(c) = rest.next()
        {
            first.push(' ');
            first.push_str(c);
        }
        let rest: Vec<&String> = rest.collect();
        if rest.is_empty() {
            self.0.push(first);
            return self;
        }
        self.0.push(format!("{first} \\"));
        for (i, c) in rest.iter().enumerate() {
            let joiner = if i == 0 && !mounts.is_empty() { "" } else { "&& " };
            self.0.push(format!("    {joiner}{c}{}", if i + 1 < rest.len() { " \\" } else { "" }));
        }
        self
    }

    fn text(&self) -> String {
        let mut out = self.0.join("\n");
        out.push('\n');
        out
    }
}

/// Words as an exec-form array: `["node", "server.js"]`.
fn exec(words: &[String]) -> String {
    let quoted: Vec<String> = words.iter().map(|w| serde_json::to_string(w).unwrap_or_else(|_| "\"\"".into())).collect();
    format!("[{}]", quoted.join(", "))
}

fn strings(words: &[&str]) -> Vec<String> {
    words.iter().map(|w| w.to_string()).collect()
}

/// A health check that opens a TCP connection to the app with something the image already has.
fn healthcheck(df: &mut Df, probe: &[String]) {
    df.line("HEALTHCHECK --interval=30s --timeout=5s --start-period=15s --retries=3 \\");
    df.line(format!("    CMD {}", exec(probe)));
}

fn header(df: &mut Df, p: &Project) {
    let on = if p.stack == Stack::Rust { p.stack.label().to_string() } else { format!("{} {}", p.stack.label(), p.version.value) };
    let what = match p.framework {
        Some(f) => format!("{} {f} app on {on}", article(f)),
        None => format!("{} {on} app", article(&on)),
    };
    df.line(format!("# Quayside wrote this Dockerfile for {what}. Change anything you like."));
    df.blank();
}

/// "a" or "an" before a name, by how it starts.
fn article(name: &str) -> &'static str {
    if name.starts_with(['A', 'E', 'I', 'O', 'U', 'a', 'e', 'i', 'o', 'u']) { "an" } else { "a" }
}

/// The Dockerfile for a project and a base from `bases`.
pub fn dockerfile(p: &Project, base: &Base, port: Option<u16>) -> String {
    let mut df = Df::default();
    header(&mut df, p);
    match &p.app {
        App::Node(_) => node(&mut df, p, base, port),
        App::Python(_) => python(&mut df, p, base, port),
        App::Go(_) => go(&mut df, p, base, port),
        App::Dotnet(_) => dotnet(&mut df, p, base, port),
        App::Java(_) => java(&mut df, p, base, port),
        App::Rust(_) => rust(&mut df, p, base, port),
        App::Php(_) => php(&mut df, p, base, port),
        App::Ruby(_) => ruby(&mut df, p, base, port),
    }
    df.text()
}

fn expose(df: &mut Df, port: Option<u16>) {
    if let Some(port) = port {
        df.line(format!("EXPOSE {port}"));
    }
}

/// A user with a fixed id in the final stage, for images that have none of their own.
fn add_user(alpine: bool, name: &str) -> String {
    if alpine { format!("addgroup -S {name} && adduser -S -G {name} -u 10001 {name}") } else { format!("useradd --create-home --uid 10001 {name}") }
}

/// `COPY` lines for files at their places in the folder, one per destination folder.
fn copy_files(df: &mut Df, files: &[String]) {
    let mut groups: Vec<(String, Vec<&str>)> = Vec::new();
    for f in files {
        let dest = match f.rsplit_once('/') {
            Some((dir, _)) => format!("{dir}/"),
            None => "./".to_string(),
        };
        match groups.iter_mut().find(|(d, _)| *d == dest) {
            Some((_, list)) => list.push(f),
            None => groups.push((dest, vec![f])),
        }
    }
    for (dest, list) in groups {
        df.line(format!("COPY {} {dest}", list.join(" ")));
    }
}

// ───────────── Node.js ─────────────

fn node(df: &mut Df, p: &Project, base: &Base, port: Option<u16>) {
    let App::Node(app) = &p.app else { return };
    let v = &p.version.value;
    // A front end builds on Node.js whatever serves it.
    let image = match &app.kind {
        NodeKind::Static { .. } => format!("node:{v}-slim"),
        _ => base.image.clone(),
    };
    let manifests: Vec<String> = std::iter::once("package.json".to_string()).chain(app.lockfile.clone()).collect();
    let copy_manifests = format!("COPY {} ./", manifests.join(" "));
    let yarn_lock = |berry: bool| if berry { "--immutable" } else { "--frozen-lockfile" };
    // The package manager's install, its cache, and what it takes to drop dev dependencies.
    let (setup, cache, install_all, install_prod, prune): (Option<String>, &str, String, String, String) = match app.pm {
        NodePm::Npm { lock } => {
            let install = if lock { "npm ci" } else { "npm install" };
            (None, "/root/.npm", install.to_string(), format!("{install} --omit=dev"), "npm prune --omit=dev".into())
        }
        NodePm::Pnpm => (
            Some("npm install --global --force corepack && corepack enable".into()),
            "/root/.local/share/pnpm/store",
            "pnpm install --frozen-lockfile".into(),
            "pnpm install --frozen-lockfile --prod".into(),
            "pnpm prune --prod".into(),
        ),
        NodePm::Yarn { berry } => (
            Some("npm install --global --force corepack && corepack enable".into()),
            if berry { "/root/.yarn/berry/cache" } else { "/usr/local/share/.cache/yarn" },
            format!("yarn install {}", yarn_lock(berry)),
            if berry { "yarn workspaces focus --all --production".into() } else { "yarn install --frozen-lockfile --production".into() },
            if berry {
                "yarn workspaces focus --all --production".into()
            } else {
                "yarn install --frozen-lockfile --production --ignore-scripts --prefer-offline".into()
            },
        ),
        NodePm::Bun => (
            None,
            "/root/.bun/install/cache",
            "bun install --frozen-lockfile".into(),
            "bun install --frozen-lockfile --production".into(),
            "rm -rf node_modules && bun install --frozen-lockfile --production".into(),
        ),
    };
    let user = if matches!(app.pm, NodePm::Bun) { "bun" } else { "node" };
    let npm_cache = "/root/.npm";
    let probe = |port: u16| -> Vec<String> {
        let runtime = if matches!(app.pm, NodePm::Bun) { "bun" } else { "node" };
        strings(&[
            runtime,
            "-e",
            &format!("require('net').connect({port}, '127.0.0.1').on('connect', () => process.exit(0)).on('error', () => process.exit(1))"),
        ])
    };
    let setup_run = |df: &mut Df| {
        if let Some(s) = &setup {
            df.run(&[npm_cache], std::slice::from_ref(s));
        }
    };

    match &app.kind {
        NodeKind::Static { output } => {
            df.line("# Build the front end with its dev dependencies.");
            df.line(format!("FROM {image} AS build"));
            df.line("WORKDIR /app");
            setup_run(df);
            df.line(&copy_manifests);
            df.run(&[cache], std::slice::from_ref(&install_all));
            df.line("COPY . .");
            df.run(&[], &[script_run(app.pm, "build")]);
            df.blank();
            df.line("# Serve the built files with nginx as a non-root user.");
            df.line(format!("FROM {}", base.image));
            df.line(format!("COPY --from=build /app/{output} /usr/share/nginx/html"));
            df.line("USER 101");
            expose(df, Some(8080));
            healthcheck(df, &strings(&["wget", "--quiet", "--spider", "http://127.0.0.1:8080/"]));
        }
        NodeKind::Next { standalone: true } => {
            df.line("# Build the app with its dev dependencies.");
            df.line(format!("FROM {image} AS build"));
            df.line("WORKDIR /app");
            df.line("ENV NEXT_TELEMETRY_DISABLED=1");
            setup_run(df);
            df.line(&copy_manifests);
            df.run(&[cache], std::slice::from_ref(&install_all));
            df.line("COPY . .");
            df.run(&[], &[script_run(app.pm, "build")]);
            df.blank();
            df.line("# Next.js's standalone output holds the server and only the packages it uses.");
            df.line(format!("FROM {}", base.image));
            df.line("WORKDIR /app");
            df.line(format!("ENV NODE_ENV=production NEXT_TELEMETRY_DISABLED=1 PORT={} HOSTNAME=0.0.0.0", port.unwrap_or(3000)));
            if app.public {
                df.line("COPY --from=build /app/public ./public");
            }
            df.line(format!("COPY --from=build --chown={user}:{user} /app/.next/standalone ./"));
            df.line(format!("COPY --from=build --chown={user}:{user} /app/.next/static ./.next/static"));
            df.line(format!("USER {user}"));
            expose(df, port);
            if let Some(port) = port {
                healthcheck(df, &probe(port));
            }
            df.line(format!("CMD {}", exec(&app.run)));
        }
        _ if app.build => {
            df.line("# Build the app with its dev dependencies, then drop them.");
            df.line(format!("FROM {image} AS build"));
            df.line("WORKDIR /app");
            setup_run(df);
            df.line(&copy_manifests);
            df.run(&[cache], std::slice::from_ref(&install_all));
            df.line("COPY . .");
            df.run(&[cache], &[script_run(app.pm, "build"), prune]);
            df.blank();
            df.line(format!("FROM {}", base.image));
            df.line("WORKDIR /app");
            df.line("ENV NODE_ENV=production");
            df.line(format!("COPY --from=build --chown={user}:{user} /app ./"));
            df.line(format!("USER {user}"));
            expose(df, port);
            if let Some(port) = port {
                healthcheck(df, &probe(port));
            }
            df.line(format!("CMD {}", exec(&runtime_words(app.pm, &app.run))));
        }
        _ if !app.runtime_deps => {
            df.line("# package.json lists no dependencies, so there's nothing to install.");
            df.line(format!("FROM {}", base.image));
            df.line("WORKDIR /app");
            df.line("ENV NODE_ENV=production");
            if app.via_script
                && let Some(setup) = &setup
            {
                df.run(&[npm_cache], std::slice::from_ref(setup));
            }
            df.line("COPY . .");
            df.line(format!("USER {user}"));
            expose(df, port);
            if let Some(port) = port {
                healthcheck(df, &probe(port));
            }
            df.line(format!("CMD {}", exec(&runtime_words(app.pm, &app.run))));
        }
        _ => {
            df.line("# Production dependencies install in their own stage, so editing code doesn't reinstall them.");
            df.line(format!("FROM {image} AS deps"));
            df.line("WORKDIR /app");
            setup_run(df);
            df.line(&copy_manifests);
            df.run(&[cache], std::slice::from_ref(&install_prod));
            df.blank();
            df.line(format!("FROM {}", base.image));
            df.line("WORKDIR /app");
            df.line("ENV NODE_ENV=production");
            if app.via_script
                && let Some(setup) = &setup
            {
                df.run(&[npm_cache], std::slice::from_ref(setup));
            }
            df.line("COPY --from=deps /app/node_modules ./node_modules");
            df.line("COPY . .");
            df.line(format!("USER {user}"));
            expose(df, port);
            if let Some(port) = port {
                healthcheck(df, &probe(port));
            }
            df.line(format!("CMD {}", exec(&runtime_words(app.pm, &app.run))));
        }
    }
}

fn script_run(pm: NodePm, script: &str) -> String {
    match pm {
        NodePm::Npm { .. } => format!("npm run {script}"),
        NodePm::Pnpm => format!("pnpm run {script}"),
        NodePm::Yarn { .. } => format!("yarn run {script}"),
        NodePm::Bun => format!("bun run {script}"),
    }
}

/// What the container runs: Bun runs scripts itself where Node.js would.
fn runtime_words(pm: NodePm, run: &[String]) -> Vec<String> {
    let mut words = run.to_vec();
    if matches!(pm, NodePm::Bun) && words.first().is_some_and(|w| w == "node") {
        words[0] = "bun".into();
    }
    words
}

// ───────────── Python ─────────────

fn python(df: &mut Df, p: &Project, base: &Base, port: Option<u16>) {
    let App::Python(app) = &p.app else { return };
    let alpine = base.id == "alpine";
    let uv_copy = format!("COPY --from=ghcr.io/astral-sh/uv:{UV} /uv /bin/");
    df.line("# Dependencies install into a virtual environment in their own stage.");
    df.line(format!("FROM {} AS build", base.image));
    df.line("WORKDIR /app");
    match &app.tool {
        PyTool::Uv => {
            df.line(&uv_copy);
            df.line("ENV UV_COMPILE_BYTECODE=1 UV_LINK_MODE=copy UV_PROJECT_ENVIRONMENT=/opt/venv");
            df.line("COPY pyproject.toml uv.lock ./");
            df.run(&["/root/.cache/uv"], &["uv sync --frozen --no-install-project --no-dev".into()]);
        }
        PyTool::Poetry => {
            df.line("ENV POETRY_VIRTUALENVS_CREATE=false VIRTUAL_ENV=/opt/venv PATH=\"/opt/venv/bin:$PATH\"");
            df.run(
                &["/root/.cache/pip"],
                &["python -m venv /opt/venv".into(), "python -m venv /opt/poetry".into(), "/opt/poetry/bin/pip install poetry".into()],
            );
            df.line(format!("COPY pyproject.toml{} ./", if p.tool.from.as_deref() == Some("poetry.lock") { " poetry.lock" } else { "" }));
            df.run(&["/root/.cache/pypoetry"], &["/opt/poetry/bin/poetry install --no-root --only main --no-interaction".into()]);
        }
        PyTool::Pyproject => {
            df.line(&uv_copy);
            df.line("ENV UV_COMPILE_BYTECODE=1 UV_LINK_MODE=copy");
            df.line("COPY pyproject.toml ./");
            df.run(&["/root/.cache/uv"], &["uv venv /opt/venv".into(), "uv pip install --python /opt/venv/bin/python -r pyproject.toml".into()]);
        }
        PyTool::Pip { file } if file.is_empty() => {
            df.line("RUN python -m venv /opt/venv");
        }
        PyTool::Pip { file } => {
            let (source, dest) = match file.rsplit_once('/') {
                Some((dir, _)) => (format!("{dir}/"), format!("./{dir}/")),
                None => (file.clone(), "./".to_string()),
            };
            df.line("ENV PATH=\"/opt/venv/bin:$PATH\"");
            df.line(format!("COPY {source} {dest}"));
            df.run(&["/root/.cache/pip"], &["python -m venv /opt/venv".into(), format!("pip install -r {file}")]);
        }
    }
    df.blank();
    df.line(format!("FROM {}", base.image));
    df.line("WORKDIR /app");
    df.line("ENV PATH=\"/opt/venv/bin:$PATH\" PYTHONDONTWRITEBYTECODE=1 PYTHONUNBUFFERED=1");
    df.run(&[], &[add_user(alpine, "app")]);
    df.line("COPY --from=build /opt/venv /opt/venv");
    df.line("COPY . .");
    df.line("USER app");
    expose(df, port);
    if let Some(port) = port.filter(|_| app.kind != PyKind::Script) {
        healthcheck(df, &strings(&["python", "-c", &format!("import socket; socket.create_connection(('127.0.0.1', {port}), 2)")]));
    }
    df.line(format!("CMD {}", exec(&with_port(&app.run, port))));
}

/// The run words with the app's port changed to the one chosen.
fn with_port(run: &[String], port: Option<u16>) -> Vec<String> {
    let Some(port) = port else { return run.to_vec() };
    let mut words = run.to_vec();
    for i in 0..words.len() {
        if words[i] == "--port" && i + 1 < words.len() {
            words[i + 1] = port.to_string();
        } else if let Some(host) = words[i].strip_suffix(|c: char| c.is_ascii_digit()).and(words[i].rsplit_once(':')).map(|(h, _)| h.to_string())
            && (host == "0.0.0.0" || host.is_empty())
            && words[i].rsplit_once(':').is_some_and(|(_, p)| p.parse::<u16>().is_ok())
        {
            words[i] = format!("{host}:{port}");
        } else if words[i] == "-p" && i + 1 < words.len() && words[i + 1].parse::<u16>().is_ok() {
            words[i + 1] = port.to_string();
        }
    }
    words
}

// ───────────── Go ─────────────

fn go(df: &mut Df, p: &Project, base: &Base, port: Option<u16>) {
    let App::Go(app) = &p.app else { return };
    df.line("# Compile a static binary; the module download is cached between builds.");
    df.line(format!("FROM golang:{} AS build", newer(&p.version.value, GO)));
    df.line("WORKDIR /src");
    df.line(if app.sum { "COPY go.mod go.sum ./" } else { "COPY go.mod ./" });
    df.run(&["/go/pkg/mod"], &["go mod download".into()]);
    df.line("COPY . .");
    df.run(&["/go/pkg/mod", "/root/.cache/go-build"], &[format!("CGO_ENABLED=0 go build -trimpath -ldflags=\"-s -w\" -o /out/app {}", app.package)]);
    df.blank();
    df.line(format!("FROM {}", base.image));
    if base.id == "alpine" {
        df.run(&[], &[add_user(true, "app")]);
        df.line("COPY --from=build /out/app /usr/local/bin/app");
        df.line("USER app");
        expose(df, port);
        df.line(format!("ENTRYPOINT {}", exec(&strings(&["/usr/local/bin/app"]))));
    } else {
        df.line("COPY --from=build /out/app /app");
        expose(df, port);
        df.line(format!("ENTRYPOINT {}", exec(&strings(&["/app"]))));
    }
}

// ───────────── .NET ─────────────

fn dotnet(df: &mut Df, p: &Project, base: &Base, port: Option<u16>) {
    let App::Dotnet(app) = &p.app else { return };
    let v = &p.version.value;
    // Only the .NET 10 SDK and later build a C# file on its own; such files publish with native AOT
    // by default, which the SDK image can't do, so they publish for the runtime image instead.
    let (sdk, aot) = if app.file_based {
        let major: u32 = v.split('.').next().and_then(|m| m.parse().ok()).unwrap_or(0);
        (if major < 10 { "10.0" } else { v.as_str() }, " -p:PublishAot=false")
    } else {
        (v.as_str(), "")
    };
    if app.file_based {
        df.line("# Restore NuGet packages first, so they're only fetched again when the app's file or its build settings change.");
    } else {
        df.line("# Restore NuGet packages first, so they're only fetched again when a project file changes.");
    }
    df.line(format!("FROM mcr.microsoft.com/dotnet/sdk:{sdk} AS build"));
    df.line("WORKDIR /src");
    copy_files(df, &app.restore_inputs);
    df.run(&["/root/.nuget/packages"], &[format!("dotnet restore {}{aot}", app.project)]);
    df.line("COPY . .");
    df.run(&["/root/.nuget/packages"], &[format!("dotnet publish {} --configuration Release --no-restore --output /app{aot}", app.project)]);
    df.blank();
    df.line(format!("FROM {}", base.image));
    df.line("WORKDIR /app");
    df.line("COPY --from=build /app ./");
    df.line("USER $APP_UID");
    if app.web {
        if let Some(port) = port.filter(|p| *p != 8080) {
            df.line(format!("ENV ASPNETCORE_HTTP_PORTS={port}"));
        }
        expose(df, port);
    }
    df.line(format!("ENTRYPOINT {}", exec(&strings(&["dotnet", &format!("{}.dll", app.assembly)]))));
}

// ───────────── Java ─────────────

fn java(df: &mut Df, p: &Project, base: &Base, port: Option<u16>) {
    let App::Java(app) = &p.app else { return };
    let v = &p.version.value;
    let copy_inputs = |df: &mut Df| copy_files(df, &app.inputs);
    match app.build {
        JavaBuild::Maven => {
            df.line(if app.inputs.is_empty() {
                "# Build the jar; downloaded dependencies are cached between builds."
            } else {
                "# Download dependencies first, so they're only fetched again when pom.xml changes."
            });
            df.line(format!("FROM maven:3-eclipse-temurin-{v} AS build"));
            df.line("WORKDIR /src");
            if !app.inputs.is_empty() {
                copy_inputs(df);
                df.run(&["/root/.m2"], &["mvn --batch-mode --quiet dependency:go-offline".into()]);
            }
            df.line("COPY . .");
            df.run(
                &["/root/.m2"],
                &[
                    "mvn --batch-mode --quiet package -DskipTests".into(),
                    "mkdir -p /out".into(),
                    "cp \"$(ls target/*.jar | grep -v -- '-plain.jar' | head -n 1)\" /out/app.jar".into(),
                ],
            );
        }
        JavaBuild::Gradle { .. } => {
            df.line(if app.inputs.is_empty() {
                "# Build the jar; downloaded dependencies are cached between builds."
            } else {
                "# Resolve dependencies first, so they're only fetched again when the build files change."
            });
            df.line(format!("FROM gradle:jdk{v} AS build"));
            df.line("WORKDIR /src");
            if !app.inputs.is_empty() {
                copy_inputs(df);
                df.run(&["/home/gradle/.gradle"], &["gradle --no-daemon --quiet dependencies".into()]);
            }
            df.line("COPY . .");
            df.run(
                &["/home/gradle/.gradle"],
                &[
                    format!("gradle --no-daemon --quiet {}", if app.spring { "bootJar" } else { "jar" }),
                    "mkdir -p /out".into(),
                    "cp \"$(ls build/libs/*.jar | grep -v -- '-plain.jar' | head -n 1)\" /out/app.jar".into(),
                ],
            );
        }
    }
    df.blank();
    df.line(format!("FROM {}", base.image));
    df.line("WORKDIR /app");
    df.run(&[], &[if base.id == "alpine" { add_user(true, "app") } else { "useradd --system --uid 10001 --no-create-home app".into() }]);
    df.line("COPY --from=build /out/app.jar ./app.jar");
    df.line("USER app");
    expose(df, port);
    let mut run = strings(&["java", "-jar", "/app/app.jar"]);
    if let Some(port) = port.filter(|chosen| app.spring && Some(*chosen) != p.port()) {
        run.insert(1, format!("-Dserver.port={port}"));
    }
    df.line(format!("ENTRYPOINT {}", exec(&run)));
}

// ───────────── Rust ─────────────

/// The first Rust release whose official image has a Debian 13 (trixie) variant.
const RUST_ON_TRIXIE: (u32, u32) = (1, 88);

fn rust(df: &mut Df, p: &Project, base: &Base, port: Option<u16>) {
    let App::Rust(app) = &p.app else { return };
    let pinned = app.toolchain.as_deref().map(|t| {
        let mut parts = t.split('.').map(|n| n.parse::<u32>().unwrap_or(0));
        (t, (parts.next().unwrap_or(0), parts.next().unwrap_or(u32::MAX)))
    });
    match pinned {
        // Images of older toolchains are on Debian 12; glibc and libssl.so.3 keep what they build running on Debian 13.
        Some((t, version)) if version < RUST_ON_TRIXIE => {
            df.line(format!("# Rust {t}'s image is on Debian 12; what it builds also runs on Debian 13. The registry and target folders are cached."));
            df.line(format!("FROM rust:{t}-bookworm AS build"));
        }
        _ => {
            df.line("# Compile on the same Debian release the final image uses; the registry and target folders are cached.");
            df.line(format!("FROM rust:{}-trixie AS build", pinned.map_or("1", |(t, _)| t)));
        }
    }
    df.line("WORKDIR /src");
    df.line("COPY . .");
    df.run(
        &["/usr/local/cargo/registry", "/src/target"],
        &[
            format!("cargo build --release{}", if app.locked { " --locked" } else { "" }),
            "mkdir -p /out".into(),
            format!("cp target/release/{} /out/app", app.binary),
        ],
    );
    df.blank();
    df.line(format!("FROM {}", base.image));
    if base.id == "debian" {
        df.run(
            &[],
            &[
                "apt-get update".into(),
                "apt-get install -y --no-install-recommends ca-certificates libssl3t64".into(),
                "rm -rf /var/lib/apt/lists/*".into(),
                "useradd --system --uid 10001 --no-create-home app".into(),
            ],
        );
        df.line("COPY --from=build /out/app /usr/local/bin/app");
        df.line("USER app");
    } else {
        df.line("COPY --from=build /out/app /usr/local/bin/app");
    }
    expose(df, port);
    df.line(format!("ENTRYPOINT {}", exec(&strings(&["/usr/local/bin/app"]))));
}

// ───────────── PHP ─────────────

fn php(df: &mut Df, p: &Project, base: &Base, port: Option<u16>) {
    let App::Php(app) = &p.app else { return };
    let port = port.unwrap_or(8080);
    if app.composer {
        df.line("# Install Composer packages in their own stage; the runtime image doesn't need Composer.");
        df.line("FROM composer:2 AS vendor");
        df.line("WORKDIR /app");
        df.line(if app.lock { "COPY composer.json composer.lock ./" } else { "COPY composer.json ./" });
        df.run(&["/tmp/cache"], &["composer install --no-dev --no-scripts --no-autoloader --prefer-dist --no-interaction --ignore-platform-reqs".into()]);
        df.line("COPY . .");
        df.run(&[], &["composer dump-autoload --optimize --no-dev --no-interaction".into()]);
        df.blank();
    }
    df.line(format!("FROM {}", base.image));
    let mut setup = Vec::new();
    if let Some(root) = &app.docroot {
        df.line(format!("ENV APACHE_DOCUMENT_ROOT=/var/www/html/{root}"));
        setup.push("sed -ri -e 's!/var/www/html!${APACHE_DOCUMENT_ROOT}!g' /etc/apache2/sites-available/*.conf /etc/apache2/apache2.conf".to_string());
    }
    setup.push(format!("sed -ri -e 's/^Listen 80$/Listen {port}/' /etc/apache2/ports.conf"));
    setup.push(format!("sed -ri -e 's/:80>/:{port}>/' /etc/apache2/sites-available/000-default.conf"));
    setup.push("a2enmod rewrite".into());
    df.run(&[], &setup);
    df.line("COPY --chown=www-data:www-data . /var/www/html");
    if app.composer {
        df.line("COPY --from=vendor --chown=www-data:www-data /app/vendor /var/www/html/vendor");
    }
    df.line("USER www-data");
    expose(df, Some(port));
    healthcheck(df, &strings(&["php", "-r", &format!("exit(@fsockopen('127.0.0.1', {port}) ? 0 : 1);")]));
}

// ───────────── Ruby ─────────────

fn ruby(df: &mut Df, p: &Project, base: &Base, port: Option<u16>) {
    let App::Ruby(app) = &p.app else { return };
    let alpine = base.id == "alpine";
    let workdir = if app.kind == RubyKind::Rails { "/rails" } else { "/app" };
    let bundle_env = "BUNDLE_DEPLOYMENT=1 BUNDLE_PATH=/usr/local/bundle BUNDLE_WITHOUT=\"development:test\"";
    let install = |packages: &[&str]| -> Vec<String> {
        if alpine {
            let mapped: Vec<&str> = packages
                .iter()
                .map(|p| match *p {
                    "build-essential" => "build-base",
                    "pkg-config" => "pkgconf",
                    "libpq-dev" => "postgresql-dev",
                    "libpq5" => "libpq",
                    "default-libmysqlclient-dev" => "mariadb-dev",
                    "default-mysql-client" => "mariadb-connector-c",
                    "libyaml-dev" => "yaml-dev",
                    other => other,
                })
                .collect();
            vec![format!("apk add --no-cache {}", mapped.join(" "))]
        } else {
            vec!["apt-get update".into(), format!("apt-get install -y --no-install-recommends {}", packages.join(" ")), "rm -rf /var/lib/apt/lists/*".into()]
        }
    };
    df.line("# Gems with native extensions compile here, so the final image has no compilers.");
    df.line(format!("FROM {} AS build", base.image));
    df.line(format!("WORKDIR {workdir}"));
    df.line(format!("ENV {bundle_env}"));
    df.run(&[], &install(&app.build_packages));
    df.line(if app.lock { "COPY Gemfile Gemfile.lock ./" } else { "COPY Gemfile ./" });
    df.run(&[], &["bundle install".into(), "rm -rf ~/.bundle \"${BUNDLE_PATH}\"/ruby/*/cache".into()]);
    if app.assets {
        df.line("COPY . .");
        df.run(&[], &["SECRET_KEY_BASE_DUMMY=1 bundle exec rails assets:precompile".into()]);
    }
    df.blank();
    df.line(format!("FROM {}", base.image));
    df.line(format!("WORKDIR {workdir}"));
    let user = if app.kind == RubyKind::Rails { "rails" } else { "app" };
    df.line(format!("ENV {bundle_env}{}", if app.kind == RubyKind::Rails { " RAILS_ENV=production" } else { "" }));
    let mut setup = Vec::new();
    if !app.runtime_packages.is_empty() {
        setup.extend(install(&app.runtime_packages));
    }
    setup.push(add_user(alpine, user));
    df.run(&[], &setup);
    df.line("COPY --from=build /usr/local/bundle /usr/local/bundle");
    df.line(format!("COPY --chown={user}:{user} . ."));
    if app.assets {
        df.line(format!("COPY --from=build --chown={user}:{user} {workdir}/public/assets ./public/assets"));
    }
    df.line(format!("USER {user}"));
    expose(df, port);
    if let Some(port) = port {
        healthcheck(df, &strings(&["ruby", "-rsocket", "-e", &format!("TCPSocket.new('127.0.0.1', {port}).close")]));
    }
    df.line(format!("CMD {}", exec(&with_port(&app.run, port))));
}

// ───────────── .dockerignore ─────────────

/// What the build doesn't need, for a stack, beyond what every project leaves out.
fn ignored_for(p: &Project) -> Vec<&'static str> {
    match &p.app {
        App::Node(app) => {
            let mut out = vec!["**/node_modules", "npm-debug.log*", "yarn-error.log*", "coverage", ".turbo"];
            if app.build || matches!(app.kind, NodeKind::Next { .. } | NodeKind::Static { .. }) {
                out.extend(["dist", "build", ".next"]);
            }
            out
        }
        App::Python(_) => vec!["**/__pycache__", "**/*.py[cod]", ".venv", "venv", ".pytest_cache", ".mypy_cache", ".ruff_cache", "*.egg-info", "dist", "build"],
        App::Go(_) => vec!["bin", "*.test", "coverage.out"],
        App::Dotnet(_) => vec!["**/bin", "**/obj", "**/*.user", "TestResults"],
        App::Java(app) => match app.build {
            JavaBuild::Maven => vec!["target"],
            JavaBuild::Gradle { .. } => vec!["build", ".gradle"],
        },
        App::Rust(_) => vec!["target"],
        App::Php(_) => vec!["vendor", "**/node_modules", "storage/logs/*", "bootstrap/cache/*.php"],
        App::Ruby(_) => vec!["vendor/bundle", "log/*", "tmp/*", "storage/*", "public/assets", "**/node_modules"],
    }
}

const COMMON_IGNORED: [&str; 12] = [
    ".git",
    ".env*",
    "!.env.example",
    "**/.DS_Store",
    ".vs",
    ".vscode",
    ".idea",
    "Dockerfile*",
    ".dockerignore",
    "compose*.y*ml",
    "docker-compose*.y*ml",
    "*.log",
];

/// The `.dockerignore` for a project. An existing one keeps every line, with what's missing added at the end.
pub fn dockerignore(p: &Project, extra: &[String], existing: Option<&str>) -> String {
    let mut wanted: Vec<String> = COMMON_IGNORED.iter().map(|s| s.to_string()).collect();
    for entry in ignored_for(p).into_iter().map(str::to_string).chain(extra.iter().cloned()) {
        if !wanted.contains(&entry) {
            wanted.push(entry);
        }
    }
    match existing {
        Some(text) => {
            let have: Vec<&str> = text.lines().map(str::trim).collect();
            let missing: Vec<String> = wanted.into_iter().filter(|w| !have.contains(&w.as_str())).collect();
            if missing.is_empty() {
                return text.to_string();
            }
            let mut out = text.trim_end_matches(['\n', '\r']).to_string();
            if !out.is_empty() {
                out.push_str("\n\n");
            }
            out.push_str("# Added by Quayside\n");
            out.push_str(&missing.join("\n"));
            out.push('\n');
            out
        }
        None => {
            let mut out = format!("# Quayside wrote this for a {} app. What's listed here stays out of the image's build.\n", p.stack.label());
            out.push_str(&wanted.join("\n"));
            out.push('\n');
            out
        }
    }
}

// ───────────── compose.yaml ─────────────

/// A service name for the project: `web` when it serves on a port, `app` otherwise.
pub fn service_name(port: Option<u16>) -> &'static str {
    if port.is_some() { "web" } else { "app" }
}

/// The compose file: one service built from the folder, its port, an optional `.env`, and the
/// `develop:` block of watch rules.
pub fn compose(p: &Project, service: &str, port: Option<u16>, dockerfile: &str, develop: &[String]) -> String {
    let mut out = vec![
        format!("# Quayside wrote this for a {} app. Run it on Quayside's Apps page, or with docker compose up --watch.", p.stack.label()),
        "services:".to_string(),
        format!("  {service}:"),
    ];
    if dockerfile == "Dockerfile" {
        out.push("    build: .".into());
    } else {
        out.extend(["    build:".to_string(), "      context: .".to_string(), format!("      dockerfile: {dockerfile}")]);
    }
    // No `init: true`: WSL Containers can't run an init process, and the file should start on every engine.
    if let Some(port) = port {
        out.extend(["    ports:".to_string(), format!("      - \"{port}:{port}\"")]);
    }
    out.extend(["    env_file:".to_string(), "      - path: .env".to_string(), "        required: false".to_string()]);
    out.extend(develop.iter().cloned());
    let mut text = out.join("\n");
    text.push('\n');
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_lines_join_commands_and_mounts() {
        let mut df = Df::default();
        df.run(&["/root/.npm"], &["npm ci".into()]);
        df.run(&[], &["npm run build".into(), "npm prune --omit=dev".into()]);
        df.run(&[], &["echo one".into()]);
        assert_eq!(df.text(), "RUN --mount=type=cache,target=/root/.npm \\\n    npm ci\nRUN npm run build \\\n    && npm prune --omit=dev\nRUN echo one\n");
    }

    #[test]
    fn exec_form_quotes_each_word() {
        assert_eq!(exec(&strings(&["node", "-e", "a \"b\""])), r#"["node", "-e", "a \"b\""]"#);
    }

    #[test]
    fn the_chosen_port_replaces_the_detected_one() {
        assert_eq!(
            with_port(&strings(&["uvicorn", "main:app", "--host", "0.0.0.0", "--port", "8000"]), Some(9000)),
            strings(&["uvicorn", "main:app", "--host", "0.0.0.0", "--port", "9000"])
        );
        assert_eq!(
            with_port(&strings(&["gunicorn", "app:app", "--bind", "0.0.0.0:8000"]), Some(8001)),
            strings(&["gunicorn", "app:app", "--bind", "0.0.0.0:8001"])
        );
        assert_eq!(with_port(&strings(&["./bin/rails", "server", "-b", "0.0.0.0", "-p", "3000"]), Some(3001))[5], "3001");
        assert_eq!(with_port(&strings(&["python", "main.py"]), Some(1)), strings(&["python", "main.py"]));
    }
}
