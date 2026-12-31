/**
 * What each Dockerfile instruction does, for the workbench's popovers and its Learn panel. Plain
 * and short; each gotcha is one Quayside's checks look for, or one that surprises people.
 */
import { t } from "./i18n";

export interface InstructionDoc {
  keyword: string;
  summary: string;
  forms: string[];
  gotchas: string[];
}

export const INSTRUCTIONS: Record<string, InstructionDoc> = {
  FROM: {
    keyword: "FROM",
    get summary() {
      return t("dockerfileDocs.instruction.from.summary", "Starts a build stage from an image, or from an earlier stage by its name. The last stage is the image you get.");
    },
    forms: ["FROM image:tag", "FROM image:tag AS name", "FROM --platform=$BUILDPLATFORM image:tag AS build"],
    get gotchas() {
      return [
        t("dockerfileDocs.instruction.from.untagged", "Without a tag you get :latest, which changes when the publisher releases."),
        t("dockerfileDocs.instruction.from.freshStage", "Each FROM starts fresh: files, ENV and ARG from earlier stages don't carry over unless you COPY --from them."),
        t("dockerfileDocs.instruction.from.argScope", "ARGs declared before the first FROM can only be used in FROM lines."),
        t("dockerfileDocs.instruction.from.endOfLife", "A base past its end of life gets no more security fixes. The Security tab says when yours ends."),
      ];
    },
  },
  RUN: {
    keyword: "RUN",
    get summary() {
      return t("dockerfileDocs.instruction.run.summary", "Runs a command at build time and saves what it changed as a new layer.");
    },
    get forms() {
      return [
        t("dockerfileDocs.form.shellThroughSh", "{{form}} (shell form, through /bin/sh -c)", { form: "RUN command" }),
        t("dockerfileDocs.form.execNoShell", "{{form}} (exec form, no shell)", { form: 'RUN ["program", "arg"]' }),
        "RUN --mount=type=cache,target=/root/.npm npm ci",
      ];
    },
    get gotchas() {
      return [
        t("dockerfileDocs.instruction.run.cleanUp", "Files deleted in a later RUN are still stored in the earlier layer. Clean up in the same RUN that made them."),
        t("dockerfileDocs.instruction.run.cd", "cd only lasts for that RUN. Use WORKDIR to change folders for what follows."),
        t("dockerfileDocs.instruction.run.cache", "Docker reuses a RUN's cached layer while its text and everything before it are unchanged, even if the internet has moved on."),
      ];
    },
  },
  CMD: {
    keyword: "CMD",
    get summary() {
      return t("dockerfileDocs.instruction.cmd.summary", "The default command when a container starts. docker run arguments replace it.");
    },
    get forms() {
      return [
        t("dockerfileDocs.form.exec", "{{form}} (exec form)", { form: 'CMD ["node", "server.js"]' }),
        t("dockerfileDocs.form.entrypointArgs", "{{form}} (arguments for ENTRYPOINT)", { form: 'CMD ["--port", "80"]' }),
        t("dockerfileDocs.form.shell", "{{form}} (shell form)", { form: "CMD node server.js" }),
      ];
    },
    get gotchas() {
      return [
        t("dockerfileDocs.instruction.cmd.signals", "In shell form the shell is process 1 and doesn't pass SIGTERM on, so docker stop waits 10 seconds, then kills the app."),
        t("dockerfileDocs.instruction.cmd.lastOnly", "Only the last CMD in a stage counts."),
        t("dockerfileDocs.instruction.cmd.withEntrypoint", "With an ENTRYPOINT, CMD becomes its default arguments."),
      ];
    },
  },
  ENTRYPOINT: {
    keyword: "ENTRYPOINT",
    get summary() {
      return t("dockerfileDocs.instruction.entrypoint.summary", "The program the container always runs. docker run arguments, or CMD, are passed to it.");
    },
    get forms() {
      return [
        t("dockerfileDocs.form.exec", "{{form}} (exec form)", { form: 'ENTRYPOINT ["/app/server"]' }),
        t("dockerfileDocs.form.shell", "{{form}} (shell form)", { form: "ENTRYPOINT /app/server" }),
      ];
    },
    get gotchas() {
      return [
        t("dockerfileDocs.instruction.entrypoint.shellForm", "In shell form it ignores CMD and docker run arguments, and your program isn't process 1."),
        t("dockerfileDocs.instruction.entrypoint.override", "Override it with docker run --entrypoint."),
        t("dockerfileDocs.instruction.entrypoint.mixedForms", "An exec-form ENTRYPOINT with a shell-form CMD receives /bin/sh -c and the command as arguments."),
      ];
    },
  },
  COPY: {
    keyword: "COPY",
    get summary() {
      return t("dockerfileDocs.instruction.copy.summary", "Copies files from the build context, or from another stage with --from, into the image.");
    },
    // i18n-ignore: Dockerfile syntax
    forms: ["COPY src dest", "COPY --from=build /out /app", "COPY --chown=app:app . /app"],
    get gotchas() {
      return [
        t("dockerfileDocs.instruction.copy.wholeContext", "COPY . copies the whole build context except what .dockerignore leaves out."),
        t("dockerfileDocs.instruction.copy.manifestsFirst", "Copy dependency manifests and install before copying the rest, so code changes don't reinstall everything."),
        t("dockerfileDocs.instruction.copy.severalSources", "With several sources, the destination must end in /."),
      ];
    },
  },
  ADD: {
    keyword: "ADD",
    get summary() {
      return t("dockerfileDocs.instruction.add.summary", "Like COPY, but it also unpacks local tar archives and can download URLs or Git repositories.");
    },
    forms: ["ADD rootfs.tar.gz /", "ADD --checksum=sha256:… https://example.com/tool /usr/bin/tool"],
    get gotchas() {
      return [
        t("dockerfileDocs.instruction.add.preferCopy", "Use COPY for plain files, so readers don't have to wonder what ADD does with them."),
        t("dockerfileDocs.instruction.add.checksum", "A URL is downloaded without any check unless you give --checksum."),
      ];
    },
  },
  ENV: {
    keyword: "ENV",
    get summary() {
      return t("dockerfileDocs.instruction.env.summary", "Sets environment variables for the steps after it and for containers made from the image.");
    },
    forms: ["ENV NODE_ENV=production", 'ENV PATH="/app/bin:$PATH"'],
    get gotchas() {
      return [
        t("dockerfileDocs.instruction.env.secrets", "ENV values are saved in the image. Anyone who pulls it can read them, so never put secrets here."),
        t("dockerfileDocs.instruction.env.keyValue", "Prefer key=value; the old ENV key value form sets one variable."),
      ];
    },
  },
  ARG: {
    keyword: "ARG",
    get summary() {
      return t("dockerfileDocs.instruction.arg.summary", "A build-time variable, set with docker build --build-arg. It isn't in the running container.");
    },
    forms: ["ARG VERSION", "ARG VERSION=1.0"],
    get gotchas() {
      return [
        t("dockerfileDocs.instruction.arg.scope", "An ARG before the first FROM is only in scope for FROM lines. Declare it again inside a stage to use it there."),
        t("dockerfileDocs.instruction.arg.history", "Values are recorded in the image's history. Use RUN --mount=type=secret for secrets."),
      ];
    },
  },
  WORKDIR: {
    keyword: "WORKDIR",
    get summary() {
      return t("dockerfileDocs.instruction.workdir.summary", "Sets the folder that RUN, CMD, ENTRYPOINT, COPY and ADD work in, creating it if needed.");
    },
    forms: ["WORKDIR /app"],
    get gotchas() {
      return [t("dockerfileDocs.instruction.workdir.absolute", "Use an absolute path: a relative one depends on the base image's working folder.")];
    },
  },
  USER: {
    keyword: "USER",
    get summary() {
      return t("dockerfileDocs.instruction.user.summary", "The user (and group) that later steps and the container's process run as.");
    },
    forms: ["USER app", "USER 10001:10001"],
    get gotchas() {
      return [
        t("dockerfileDocs.instruction.user.root", "Without USER the container runs as root."),
        t("dockerfileDocs.instruction.user.afterRoot", "Put it after steps that need root, such as installing packages."),
      ];
    },
  },
  EXPOSE: {
    keyword: "EXPOSE",
    get summary() {
      return t("dockerfileDocs.instruction.expose.summary", "Documents which port the app listens on. It doesn't publish the port on your computer.");
    },
    forms: ["EXPOSE 8080", "EXPOSE 53/udp"],
    get gotchas() {
      return [t("dockerfileDocs.instruction.expose.publish", "Publishing happens with docker run -p or in compose, not here.")];
    },
  },
  VOLUME: {
    keyword: "VOLUME",
    get summary() {
      return t("dockerfileDocs.instruction.volume.summary", "Marks a folder as a mount point, so the engine creates an anonymous volume there when nothing is mounted.");
    },
    forms: ["VOLUME /data"],
    get gotchas() {
      return [
        t("dockerfileDocs.instruction.volume.laterChanges", "Changes a later RUN makes in that folder are thrown away."),
        t("dockerfileDocs.instruction.volume.anonymous", "Every docker run creates another anonymous volume unless you name one."),
      ];
    },
  },
  LABEL: {
    keyword: "LABEL",
    get summary() {
      return t("dockerfileDocs.instruction.label.summary", "Adds metadata to the image, such as its source, version and license.");
    },
    forms: ['LABEL org.opencontainers.image.source="https://github.com/owner/repo"'],
    get gotchas() {
      return [t("dockerfileDocs.instruction.label.oci", "Registries and scanners read the org.opencontainers.image.* labels.")];
    },
  },
  HEALTHCHECK: {
    keyword: "HEALTHCHECK",
    get summary() {
      return t("dockerfileDocs.instruction.healthcheck.summary", "A command the engine runs inside the container to tell whether the app is healthy.");
    },
    forms: ["HEALTHCHECK --interval=30s CMD wget -qO- http://localhost:8080/health || exit 1", "HEALTHCHECK NONE"],
    get gotchas() {
      return [
        t("dockerfileDocs.instruction.healthcheck.tool", "The command needs a tool the image has: curl isn't in slim or distroless images."),
        t("dockerfileDocs.instruction.healthcheck.kubernetes", "Kubernetes ignores it and uses probes."),
      ];
    },
  },
  SHELL: {
    keyword: "SHELL",
    get summary() {
      return t("dockerfileDocs.instruction.shell.summary", "Changes the shell that shell-form instructions run through.");
    },
    forms: ['SHELL ["/bin/bash", "-o", "pipefail", "-c"]'],
    get gotchas() {
      return [t("dockerfileDocs.instruction.shell.pipefail", "With pipefail, a failure anywhere in a pipe fails the RUN, not only the last command.")];
    },
  },
  STOPSIGNAL: {
    keyword: "STOPSIGNAL",
    get summary() {
      return t("dockerfileDocs.instruction.stopsignal.summary", "The signal docker stop sends to ask the container to exit.");
    },
    forms: ["STOPSIGNAL SIGQUIT"],
    get gotchas() {
      return [t("dockerfileDocs.instruction.stopsignal.otherSignal", "Set it when your program shuts down cleanly on a signal other than SIGTERM, as nginx does with SIGQUIT.")];
    },
  },
  ONBUILD: {
    keyword: "ONBUILD",
    get summary() {
      return t("dockerfileDocs.instruction.onbuild.summary", "An instruction saved in the image that runs when another Dockerfile builds FROM it.");
    },
    forms: ["ONBUILD COPY . /app"],
    get gotchas() {
      return [t("dockerfileDocs.instruction.onbuild.hidden", "It runs in someone else's build, where it's easy to miss. Most images don't need it.")];
    },
  },
  MAINTAINER: {
    keyword: "MAINTAINER",
    get summary() {
      return t("dockerfileDocs.instruction.maintainer.summary", "Deprecated. Use the org.opencontainers.image.authors label.");
    },
    forms: ['LABEL org.opencontainers.image.authors="you@example.com"'],
    gotchas: [],
  },
};

export interface LearnTopic {
  id: string;
  title: string;
  body: string[];
  example?: string;
}

export const LEARN: LearnTopic[] = [
  {
    id: "cmd-entrypoint",
    get title() {
      return t("dockerfileDocs.learn.cmdEntrypoint.title", "CMD and ENTRYPOINT");
    },
    get body() {
      return [
        t("dockerfileDocs.learn.cmdEntrypoint.roles", "ENTRYPOINT is the program a container always runs. CMD is the default: a whole command when there's no ENTRYPOINT, or the default arguments when there is one."),
        t("dockerfileDocs.learn.cmdEntrypoint.override", "docker run image extra replaces CMD with extra and keeps ENTRYPOINT. Use ENTRYPOINT for a program that always runs, and CMD for what people may want to change."),
      ];
    },
    example: 'ENTRYPOINT ["dotnet", "Api.dll"]\nCMD ["--urls", "http://+:8080"]\n\n# docker run api           -> dotnet Api.dll --urls http://+:8080\n# docker run api --help    -> dotnet Api.dll --help',
  },
  {
    id: "exec-shell",
    get title() {
      return t("dockerfileDocs.learn.execShell.title", "Exec form and shell form");
    },
    get body() {
      return [
        t("dockerfileDocs.learn.execShell.exec", 'Exec form (["program", "arg"]) starts your program directly, so it is process 1 and receives SIGTERM when the container stops.'),
        t("dockerfileDocs.learn.execShell.shell", "Shell form (program arg) runs through /bin/sh -c. You get variables, pipes and &&, but the shell is process 1 and doesn't pass signals on. When you need the shell, start the command with exec."),
      ];
    },
    example: 'CMD ["node", "server.js"]\n# or, when you need the shell:\nCMD ["/bin/sh", "-c", "exec node server.js --port $PORT"]',
  },
  {
    id: "arg-env",
    get title() {
      return t("dockerfileDocs.learn.argEnv.title", "ARG and ENV");
    },
    get body() {
      return [
        t("dockerfileDocs.learn.argEnv.lifetime", "ARG exists only while building and is set with --build-arg. ENV is saved in the image and set in every container."),
        t("dockerfileDocs.learn.argEnv.scope", "An ARG before the first FROM is visible only to FROM lines. Declare it again in a stage to use it there. Neither is a place for secrets: use RUN --mount=type=secret."),
      ];
    },
    example: "ARG NODE_VERSION=22\nFROM node:${NODE_VERSION}-slim\nARG NODE_VERSION\nRUN echo building on $NODE_VERSION",
  },
  {
    id: "copy-add",
    get title() {
      return t("dockerfileDocs.learn.copyAdd.title", "COPY and ADD");
    },
    get body() {
      return [t("dockerfileDocs.learn.copyAdd.which", "COPY copies files and folders. ADD also unpacks tar archives and downloads URLs. Use COPY unless you want one of those, and give a URL --checksum.")];
    },
  },
  {
    id: "layers",
    get title() {
      return t("dockerfileDocs.learn.layers.title", "Layers and the build cache");
    },
    get body() {
      return [
        t("dockerfileDocs.learn.layers.cleanUp", "Each RUN, COPY and ADD makes a layer. A file deleted in a later layer is still stored in the one that added it, so clean up in the same RUN."),
        t("dockerfileDocs.learn.layers.order", "Docker reuses cached layers until one changes, then rebuilds everything after it. Put what changes least (dependency installs) before what changes most (your code)."),
      ];
    },
    // i18n-ignore: a Dockerfile sample
    example: "COPY package.json package-lock.json ./\nRUN npm ci\nCOPY . .",
  },
  {
    id: "multi-stage",
    get title() {
      return t("dockerfileDocs.learn.multiStage.title", "Multi-stage builds");
    },
    get body() {
      return [
        t("dockerfileDocs.learn.multiStage.how", "Build in a stage that has compilers and SDKs, then start a new stage from a small runtime image and COPY --from only what runs. The final image is the last stage."),
      ];
    },
    example: 'FROM golang:1.23 AS build\nWORKDIR /src\nCOPY . .\nRUN CGO_ENABLED=0 go build -o /out/app .\n\nFROM gcr.io/distroless/static-debian12:nonroot\nCOPY --from=build /out/app /app\nENTRYPOINT ["/app"]',
  },
  {
    id: "expose-volume",
    get title() {
      return t("dockerfileDocs.learn.exposeVolume.title", "EXPOSE and VOLUME");
    },
    get body() {
      return [
        t("dockerfileDocs.learn.exposeVolume.what", "EXPOSE documents a port; it doesn't publish one. VOLUME makes the engine create an anonymous volume at that folder when nothing is mounted there, and throws away later build changes inside it."),
      ];
    },
  },
  {
    id: "secrets",
    get title() {
      return t("dockerfileDocs.learn.secrets.title", "Secrets in a build");
    },
    get body() {
      return [
        t("dockerfileDocs.learn.secrets.where", "ARG and ENV values, and every file COPY adds, stay in the image, where anyone who can pull it can read them. A token written into the Dockerfile is in its repository as well, so revoke it once it's been shared."),
        t("dockerfileDocs.learn.secrets.mount", "RUN --mount=type=secret hands a secret to the one step that needs it, and BuildKit never saves it in a layer. For SSH keys, RUN --mount=type=ssh forwards your agent instead of copying a key."),
      ];
    },
    // i18n-ignore: a Dockerfile sample
    example: "RUN --mount=type=secret,id=npmrc,target=/root/.npmrc npm ci\n\n# docker build --secret id=npmrc,src=$HOME/.npmrc .",
  },
  {
    id: "end-of-life",
    get title() {
      return t("dockerfileDocs.learn.endOfLife.title", "Base images at their end of life");
    },
    get body() {
      return [
        t("dockerfileDocs.learn.endOfLife.what", "Each release of a runtime or a Linux distribution gets security fixes until a published date. After it, problems found in that release stay in every image built on it."),
        t("dockerfileDocs.learn.endOfLife.debian", "Debian keeps fixing a release through Debian LTS for about two years after its regular support ends, and the official images get those fixes. Quayside notes a Debian base in that time and warns once LTS ends too."),
        t("dockerfileDocs.learn.endOfLife.move", "Move to a supported release, test the image, then pin its digest so every build starts from what you tested."),
      ];
    },
    // i18n-ignore: a Dockerfile sample
    example: "FROM node:26-slim@sha256:<digest>",
  },
  {
    id: "downloads",
    get title() {
      return t("dockerfileDocs.learn.downloads.title", "Downloads during a build");
    },
    get body() {
      return [
        t("dockerfileDocs.learn.downloads.check", "A download that skips its certificate check (curl -k, wget --no-check-certificate) or uses plain http:// can be swapped by anyone on the network path, and the build runs whatever arrives. Download over https, and check scripts and archives against a known SHA-256."),
      ];
    },
    // i18n-ignore: a Dockerfile sample
    example: 'ADD --checksum=sha256:<hash> https://example.com/tool.tar.gz /tmp/\n\nRUN curl -fsSLo /tmp/install.sh https://example.com/install.sh \\\n    && echo "<sha256>  /tmp/install.sh" | sha256sum -c - \\\n    && sh /tmp/install.sh',
  },
  {
    id: "buildkit-checks",
    get title() {
      return t("dockerfileDocs.learn.buildkitChecks.title", "BuildKit's checks");
    },
    get body() {
      return [
        t("dockerfileDocs.learn.buildkitChecks.what", "Docker's builder has checks of its own, which docker build --check runs without building. The Validate tab runs them on the text in the editor and marks the ones Quayside's checks find too."),
        t("dockerfileDocs.learn.buildkitChecks.skip", "Turn a check off for one Dockerfile with # check=skip=<Name> at the top, or make every warning stop the build with # check=error=true."),
      ];
    },
    // i18n-ignore: a Dockerfile sample
    example: "# syntax=docker/dockerfile:1\n# check=skip=JSONArgsRecommended;error=true",
  },
];
