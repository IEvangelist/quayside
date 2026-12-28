var builder = Host.CreateApplicationBuilder(args);
builder.Services.AddHostedService<Shop.Worker.Worker>();
builder.Build().Run();
