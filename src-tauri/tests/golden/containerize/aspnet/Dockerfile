# Quayside wrote this Dockerfile for an ASP.NET Core app on .NET 9.0. Change anything you like.

# Restore NuGet packages first, so they're only fetched again when a project file changes.
FROM mcr.microsoft.com/dotnet/sdk:9.0 AS build
WORKDIR /src
COPY Shop.Api.csproj ./
RUN --mount=type=cache,target=/root/.nuget/packages \
    dotnet restore Shop.Api.csproj
COPY . .
RUN --mount=type=cache,target=/root/.nuget/packages \
    dotnet publish Shop.Api.csproj --configuration Release --no-restore --output /app

FROM mcr.microsoft.com/dotnet/aspnet:9.0
WORKDIR /app
COPY --from=build /app ./
USER $APP_UID
EXPOSE 8080
ENTRYPOINT ["dotnet", "Shop.Api.dll"]
