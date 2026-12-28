# Quayside wrote this Dockerfile for a Spring Boot app on Java 17. Change anything you like.

# Resolve dependencies first, so they're only fetched again when the build files change.
FROM gradle:jdk17 AS build
WORKDIR /src
COPY build.gradle.kts settings.gradle.kts ./
RUN --mount=type=cache,target=/home/gradle/.gradle \
    gradle --no-daemon --quiet dependencies
COPY . .
RUN --mount=type=cache,target=/home/gradle/.gradle \
    gradle --no-daemon --quiet bootJar \
    && mkdir -p /out \
    && cp "$(ls build/libs/*.jar | grep -v -- '-plain.jar' | head -n 1)" /out/app.jar

FROM eclipse-temurin:17-jre
WORKDIR /app
RUN useradd --system --uid 10001 --no-create-home app
COPY --from=build /out/app.jar ./app.jar
USER app
EXPOSE 8080
ENTRYPOINT ["java", "-jar", "/app/app.jar"]
