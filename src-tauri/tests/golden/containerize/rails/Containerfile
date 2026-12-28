# Quayside wrote this Dockerfile for a Rails app on Ruby 3.3. Change anything you like.

# Gems with native extensions compile here, so the final image has no compilers.
FROM ruby:3.3-slim AS build
WORKDIR /rails
ENV BUNDLE_DEPLOYMENT=1 BUNDLE_PATH=/usr/local/bundle BUNDLE_WITHOUT="development:test"
RUN apt-get update \
    && apt-get install -y --no-install-recommends build-essential git pkg-config libpq-dev libyaml-dev \
    && rm -rf /var/lib/apt/lists/*
COPY Gemfile Gemfile.lock ./
RUN bundle install \
    && rm -rf ~/.bundle "${BUNDLE_PATH}"/ruby/*/cache
COPY . .
RUN SECRET_KEY_BASE_DUMMY=1 bundle exec rails assets:precompile

FROM ruby:3.3-slim
WORKDIR /rails
ENV BUNDLE_DEPLOYMENT=1 BUNDLE_PATH=/usr/local/bundle BUNDLE_WITHOUT="development:test" RAILS_ENV=production
RUN apt-get update \
    && apt-get install -y --no-install-recommends libpq5 \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --create-home --uid 10001 rails
COPY --from=build /usr/local/bundle /usr/local/bundle
COPY --chown=rails:rails . .
COPY --from=build --chown=rails:rails /rails/public/assets ./public/assets
USER rails
EXPOSE 3000
HEALTHCHECK --interval=30s --timeout=5s --start-period=15s --retries=3 \
    CMD ["ruby", "-rsocket", "-e", "TCPSocket.new('127.0.0.1', 3000).close"]
CMD ["bundle", "exec", "rails", "server", "-b", "0.0.0.0", "-p", "3000"]
