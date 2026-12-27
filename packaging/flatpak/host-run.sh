#!/bin/bash
# Runs a program on the host from inside Quayside's Flatpak sandbox:
#
#   host-run /usr/bin/docker ps
#
# Quayside writes a one-line script for each program it finds on the host (flatpak.rs), which
# calls this with the program's path there, so every way Quayside starts a program goes through it.
#
# flatpak-spawn --host hands the program this process's stdin, stdout and stderr (a terminal too)
# and passes its exit status back, and --watch-bus ends it when this process goes away. The program
# starts with the desktop session's environment, so the variables engine CLIs read are passed on
# from Quayside's, and the ones Quayside removes for a command are removed there too.
set -euo pipefail

args=(--host --watch-bus)
# A folder under home has the same path on the host. Anything else may exist only in the sandbox.
case "$PWD" in
  "$HOME" | "$HOME"/*) args+=("--directory=$PWD") ;;
  *) args+=("--directory=$HOME") ;;
esac

while IFS= read -r -d '' entry; do
  case "${entry%%=*}" in
    DOCKER_* | BUILDKIT_* | BUILDX_* | COMPOSE_* | CONTAINER_HOST | CONTAINER_CONNECTION | CONTAINERS_* | \
      REGISTRY_AUTH_FILE | KUBECONFIG | KIND_EXPERIMENTAL_PROVIDER | TESTCONTAINERS_* | GH_TOKEN | GITHUB_TOKEN | GH_HOST | \
      HTTP_PROXY | HTTPS_PROXY | NO_PROXY | ALL_PROXY | http_proxy | https_proxy | no_proxy | all_proxy | \
      SSL_CERT_FILE | SSL_CERT_DIR | NO_COLOR | TERM | COLUMNS | LINES)
      args+=("--env=$entry")
      ;;
  esac
done < <(env -0)

# Quayside removes these for some commands, so a value in the session's environment mustn't return.
for name in DOCKER_CONTEXT GH_TOKEN GITHUB_TOKEN TESTCONTAINERS_HOST_OVERRIDE TESTCONTAINERS_DOCKER_SOCKET_OVERRIDE; do
  [[ -v $name ]] || args+=("--unset-env=$name")
done

exec flatpak-spawn "${args[@]}" "$@"
