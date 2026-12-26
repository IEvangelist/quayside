/**
 * What each Dockerfile instruction does, for the workbench's popovers and its Learn panel. Plain
 * and short; each gotcha is one Quayside's checks look for, or one that surprises people.
 */

export interface InstructionDoc {
  keyword: string;
  summary: string;
  forms: string[];
  gotchas: string[];
}

export const INSTRUCTIONS: Record<string, InstructionDoc> = {
  FROM: {
    keyword: "FROM",
    summary: "Starts a build stage from an image, or from an earlier stage by its name. The last stage is the image you get.",
    forms: ["FROM image:tag", "FROM image:tag AS name", "FROM --platform=$BUILDPLATFORM image:tag AS build"],
    gotchas: [
      "Without a tag you get :latest, which changes when the publisher releases.",
      "Each FROM starts fresh: files, ENV and ARG from earlier stages don't carry over unless you COPY --from them.",
      "ARGs declared before the first FROM can only be used in FROM lines.",
    ],
  },
  RUN: {
    keyword: "RUN",
    summary: "Runs a command at build time and saves what it changed as a new layer.",
    forms: ["RUN command (shell form, through /bin/sh -c)", 'RUN ["program", "arg"] (exec form, no shell)', "RUN --mount=type=cache,target=/root/.npm npm ci"],
    gotchas: [
      "Files deleted in a later RUN are still stored in the earlier layer. Clean up in the same RUN that made them.",
      "cd only lasts for that RUN. Use WORKDIR to change folders for what follows.",
      "Docker reuses a RUN's cached layer while its text and everything before it are unchanged, even if the internet has moved on.",
    ],
  },
  CMD: {
    keyword: "CMD",
    summary: "The default command when a container starts. docker run arguments replace it.",
    forms: ['CMD ["node", "server.js"] (exec form)', 'CMD ["--port", "80"] (arguments for ENTRYPOINT)', "CMD node server.js (shell form)"],
    gotchas: [
      "In shell form the shell is process 1 and doesn't pass SIGTERM on, so docker stop waits 10 seconds, then kills the app.",
      "Only the last CMD in a stage counts.",
      "With an ENTRYPOINT, CMD becomes its default arguments.",
    ],
  },
  ENTRYPOINT: {
    keyword: "ENTRYPOINT",
    summary: "The program the container always runs. docker run arguments, or CMD, are passed to it.",
    forms: ['ENTRYPOINT ["/app/server"] (exec form)', "ENTRYPOINT /app/server (shell form)"],
    gotchas: [
      "In shell form it ignores CMD and docker run arguments, and your program isn't process 1.",
      "Override it with docker run --entrypoint.",
      "An exec-form ENTRYPOINT with a shell-form CMD receives /bin/sh -c and the command as arguments.",
    ],
  },
  COPY: {
    keyword: "COPY",
    summary: "Copies files from the build context, or from another stage with --from, into the image.",
    forms: ["COPY src dest", "COPY --from=build /out /app", "COPY --chown=app:app . /app"],
    gotchas: [
      "COPY . copies the whole build context except what .dockerignore leaves out.",
      "Copy dependency manifests and install before copying the rest, so code changes don't reinstall everything.",
      "With several sources, the destination must end in /.",
    ],
  },
  ADD: {
    keyword: "ADD",
    summary: "Like COPY, but it also unpacks local tar archives and can download URLs or Git repositories.",
    forms: ["ADD rootfs.tar.gz /", "ADD --checksum=sha256:… https://example.com/tool /usr/bin/tool"],
    gotchas: ["Use COPY for plain files, so readers don't have to wonder what ADD does with them.", "A URL is downloaded without any check unless you give --checksum."],
  },
  ENV: {
    keyword: "ENV",
    summary: "Sets environment variables for the steps after it and for containers made from the image.",
    forms: ["ENV NODE_ENV=production", 'ENV PATH="/app/bin:$PATH"'],
    gotchas: ["ENV values are saved in the image. Anyone who pulls it can read them, so never put secrets here.", "Prefer key=value; the old ENV key value form sets one variable."],
  },
  ARG: {
    keyword: "ARG",
    summary: "A build-time variable, set with docker build --build-arg. It isn't in the running container.",
    forms: ["ARG VERSION", "ARG VERSION=1.0"],
    gotchas: [
      "An ARG before the first FROM is only in scope for FROM lines. Declare it again inside a stage to use it there.",
      "Values are recorded in the image's history. Use RUN --mount=type=secret for secrets.",
    ],
  },
  WORKDIR: {
    keyword: "WORKDIR",
    summary: "Sets the folder that RUN, CMD, ENTRYPOINT, COPY and ADD work in, creating it if needed.",
    forms: ["WORKDIR /app"],
    gotchas: ["Use an absolute path: a relative one depends on the base image's working folder."],
  },
  USER: {
    keyword: "USER",
    summary: "The user (and group) that later steps and the container's process run as.",
    forms: ["USER app", "USER 10001:10001"],
    gotchas: ["Without USER the container runs as root.", "Put it after steps that need root, such as installing packages."],
  },
  EXPOSE: {
    keyword: "EXPOSE",
    summary: "Documents which port the app listens on. It doesn't publish the port on your computer.",
    forms: ["EXPOSE 8080", "EXPOSE 53/udp"],
    gotchas: ["Publishing happens with docker run -p or in compose, not here."],
  },
  VOLUME: {
    keyword: "VOLUME",
    summary: "Marks a folder as a mount point, so the engine creates an anonymous volume there when nothing is mounted.",
    forms: ["VOLUME /data"],
    gotchas: ["Changes a later RUN makes in that folder are thrown away.", "Every docker run creates another anonymous volume unless you name one."],
  },
  LABEL: {
    keyword: "LABEL",
    summary: "Adds metadata to the image, such as its source, version and license.",
    forms: ['LABEL org.opencontainers.image.source="https://github.com/owner/repo"'],
    gotchas: ["Registries and scanners read the org.opencontainers.image.* labels."],
  },
  HEALTHCHECK: {
    keyword: "HEALTHCHECK",
    summary: "A command the engine runs inside the container to tell whether the app is healthy.",
    forms: ["HEALTHCHECK --interval=30s CMD wget -qO- http://localhost:8080/health || exit 1", "HEALTHCHECK NONE"],
    gotchas: ["The command needs a tool the image has: curl isn't in slim or distroless images.", "Kubernetes ignores it and uses probes."],
  },
  SHELL: {
    keyword: "SHELL",
    summary: "Changes the shell that shell-form instructions run through.",
    forms: ['SHELL ["/bin/bash", "-o", "pipefail", "-c"]'],
    gotchas: ["With pipefail, a failure anywhere in a pipe fails the RUN, not only the last command."],
  },
  STOPSIGNAL: {
    keyword: "STOPSIGNAL",
    summary: "The signal docker stop sends to ask the container to exit.",
    forms: ["STOPSIGNAL SIGQUIT"],
    gotchas: ["Set it when your program shuts down cleanly on a signal other than SIGTERM, as nginx does with SIGQUIT."],
  },
  ONBUILD: {
    keyword: "ONBUILD",
    summary: "An instruction saved in the image that runs when another Dockerfile builds FROM it.",
    forms: ["ONBUILD COPY . /app"],
    gotchas: ["It runs in someone else's build, where it's easy to miss. Most images don't need it."],
  },
  MAINTAINER: {
    keyword: "MAINTAINER",
    summary: "Deprecated. Use the org.opencontainers.image.authors label.",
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
    title: "CMD and ENTRYPOINT",
    body: [
      "ENTRYPOINT is the program a container always runs. CMD is the default: a whole command when there's no ENTRYPOINT, or the default arguments when there is one.",
      "docker run image extra replaces CMD with extra and keeps ENTRYPOINT. Use ENTRYPOINT for a program that always runs, and CMD for what people may want to change.",
    ],
    example: 'ENTRYPOINT ["dotnet", "Api.dll"]\nCMD ["--urls", "http://+:8080"]\n\n# docker run api           -> dotnet Api.dll --urls http://+:8080\n# docker run api --help    -> dotnet Api.dll --help',
  },
  {
    id: "exec-shell",
    title: "Exec form and shell form",
    body: [
      'Exec form (["program", "arg"]) starts your program directly, so it is process 1 and receives SIGTERM when the container stops.',
      "Shell form (program arg) runs through /bin/sh -c. You get variables, pipes and &&, but the shell is process 1 and doesn't pass signals on. When you need the shell, start the command with exec.",
    ],
    example: 'CMD ["node", "server.js"]\n# or, when you need the shell:\nCMD ["/bin/sh", "-c", "exec node server.js --port $PORT"]',
  },
  {
    id: "arg-env",
    title: "ARG and ENV",
    body: [
      "ARG exists only while building and is set with --build-arg. ENV is saved in the image and set in every container.",
      "An ARG before the first FROM is visible only to FROM lines. Declare it again in a stage to use it there. Neither is a place for secrets: use RUN --mount=type=secret.",
    ],
    example: "ARG NODE_VERSION=22\nFROM node:${NODE_VERSION}-slim\nARG NODE_VERSION\nRUN echo building on $NODE_VERSION",
  },
  {
    id: "copy-add",
    title: "COPY and ADD",
    body: ["COPY copies files and folders. ADD also unpacks tar archives and downloads URLs. Use COPY unless you want one of those, and give a URL --checksum."],
  },
  {
    id: "layers",
    title: "Layers and the build cache",
    body: [
      "Each RUN, COPY and ADD makes a layer. A file deleted in a later layer is still stored in the one that added it, so clean up in the same RUN.",
      "Docker reuses cached layers until one changes, then rebuilds everything after it. Put what changes least (dependency installs) before what changes most (your code).",
    ],
    example: "COPY package.json package-lock.json ./\nRUN npm ci\nCOPY . .",
  },
  {
    id: "multi-stage",
    title: "Multi-stage builds",
    body: [
      "Build in a stage that has compilers and SDKs, then start a new stage from a small runtime image and COPY --from only what runs. The final image is the last stage.",
    ],
    example: 'FROM golang:1.23 AS build\nWORKDIR /src\nCOPY . .\nRUN CGO_ENABLED=0 go build -o /out/app .\n\nFROM gcr.io/distroless/static-debian12:nonroot\nCOPY --from=build /out/app /app\nENTRYPOINT ["/app"]',
  },
  {
    id: "expose-volume",
    title: "EXPOSE and VOLUME",
    body: [
      "EXPOSE documents a port; it doesn't publish one. VOLUME makes the engine create an anonymous volume at that folder when nothing is mounted there, and throws away later build changes inside it.",
    ],
  },
];
