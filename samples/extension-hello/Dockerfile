# A Quayside extension as an image. Quayside copies the folder the dev.quayside.extension label
# names out of a container it creates and never starts, so the image needs no command.
#
#   docker build -t ghcr.io/<you>/quayside-hello:1.0.0 .
#   docker push ghcr.io/<you>/quayside-hello:1.0.0
FROM scratch
LABEL dev.quayside.extension="/extension" \
      org.opencontainers.image.title="Hello" \
      org.opencontainers.image.description="Says hello to your running containers, and counts them for agents." \
      org.opencontainers.image.source="https://github.com/IEvangelist/quayside/tree/main/samples/extension-hello"
COPY quayside-extension.json index.html main.js style.css icon.svg /extension/
