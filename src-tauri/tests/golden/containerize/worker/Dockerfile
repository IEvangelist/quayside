# Quayside wrote this Dockerfile for a Worker app on .NET 8.0. Change anything you like.

# Restore NuGet packages first, so they're only fetched again when a project file changes.
FROM mcr.microsoft.com/dotnet/sdk:8.0 AS build
WORKDIR /src
COPY Shop.Worker.csproj ./
RUN --mount=type=cache,target=/root/.nuget/packages \
    dotnet restore Shop.Worker.csproj
COPY . .
RUN --mount=type=cache,target=/root/.nuget/packages \
    dotnet publish Shop.Worker.csproj --configuration Release --no-restore --output /app

FROM mcr.microsoft.com/dotnet/runtime:8.0
WORKDIR /app
COPY --from=build /app ./
USER $APP_UID
ENTRYPOINT ["dotnet", "Shop.Worker.dll"]
