# Quayside wrote this Dockerfile for a NestJS app on Node.js 26. Change anything you like.

# Build the app with its dev dependencies, then drop them.
FROM node:26-slim AS build
WORKDIR /app
RUN --mount=type=cache,target=/root/.npm \
    npm install --global --force corepack && corepack enable
COPY package.json pnpm-lock.yaml ./
RUN --mount=type=cache,target=/root/.local/share/pnpm/store \
    pnpm install --frozen-lockfile
COPY . .
RUN --mount=type=cache,target=/root/.local/share/pnpm/store \
    pnpm run build \
    && pnpm prune --prod

FROM node:26-slim
WORKDIR /app
ENV NODE_ENV=production
COPY --from=build --chown=node:node /app ./
USER node
EXPOSE 3000
HEALTHCHECK --interval=30s --timeout=5s --start-period=15s --retries=3 \
    CMD ["node", "-e", "require('net').connect(3000, '127.0.0.1').on('connect', () => process.exit(0)).on('error', () => process.exit(1))"]
CMD ["node", "dist/main.js"]
