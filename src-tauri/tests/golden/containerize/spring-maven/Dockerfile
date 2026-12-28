# Quayside wrote this Dockerfile for a Spring Boot app on Java 21. Change anything you like.

# Download dependencies first, so they're only fetched again when pom.xml changes.
FROM maven:3-eclipse-temurin-21 AS build
WORKDIR /src
COPY pom.xml ./
RUN --mount=type=cache,target=/root/.m2 \
    mvn --batch-mode --quiet dependency:go-offline
COPY . .
RUN --mount=type=cache,target=/root/.m2 \
    mvn --batch-mode --quiet package -DskipTests \
    && mkdir -p /out \
    && cp "$(ls target/*.jar | grep -v -- '-plain.jar' | head -n 1)" /out/app.jar

FROM eclipse-temurin:21-jre
WORKDIR /app
RUN useradd --system --uid 10001 --no-create-home app
COPY --from=build /out/app.jar ./app.jar
USER app
EXPOSE 8081
ENTRYPOINT ["java", "-jar", "/app/app.jar"]
