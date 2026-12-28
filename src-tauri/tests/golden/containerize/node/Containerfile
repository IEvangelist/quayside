# Quayside wrote this Dockerfile for a Node.js 26 app. Change anything you like.

# package.json lists no dependencies, so there's nothing to install.
FROM node:26-slim
WORKDIR /app
ENV NODE_ENV=production
COPY . .
USER node
EXPOSE 3000
HEALTHCHECK --interval=30s --timeout=5s --start-period=15s --retries=3 \
    CMD ["node", "-e", "require('net').connect(3000, '127.0.0.1').on('connect', () => process.exit(0)).on('error', () => process.exit(1))"]
CMD ["node", "server.js"]
