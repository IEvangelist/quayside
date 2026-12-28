# Quayside wrote this Dockerfile for an ASP.NET Core app on .NET 10.0. Change anything you like.

# Restore NuGet packages first, so they're only fetched again when the app's file or its build settings change.
FROM mcr.microsoft.com/dotnet/sdk:10.0 AS build
WORKDIR /src
COPY api.cs ./
RUN --mount=type=cache,target=/root/.nuget/packages \
    dotnet restore api.cs -p:PublishAot=false
COPY . .
RUN --mount=type=cache,target=/root/.nuget/packages \
    dotnet publish api.cs --configuration Release --no-restore --output /app -p:PublishAot=false

FROM mcr.microsoft.com/dotnet/aspnet:10.0
WORKDIR /app
COPY --from=build /app ./
USER $APP_UID
EXPOSE 8080
ENTRYPOINT ["dotnet", "api.dll"]
