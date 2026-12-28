# Quayside wrote this Dockerfile for an Express app on Node.js 26. Change anything you like.

# Production dependencies install in their own stage, so editing code doesn't reinstall them.
FROM node:26-slim AS deps
WORKDIR /app
RUN --mount=type=cache,target=/root/.npm \
    npm install --global --force corepack && corepack enable
COPY package.json yarn.lock ./
RUN --mount=type=cache,target=/usr/local/share/.cache/yarn \
    yarn install --frozen-lockfile --production

FROM node:26-slim
WORKDIR /app
ENV NODE_ENV=production
COPY --from=deps /app/node_modules ./node_modules
COPY . .
USER node
EXPOSE 3000
HEALTHCHECK --interval=30s --timeout=5s --start-period=15s --retries=3 \
    CMD ["node", "-e", "require('net').connect(3000, '127.0.0.1').on('connect', () => process.exit(0)).on('error', () => process.exit(1))"]
CMD ["node", "./bin/www"]
