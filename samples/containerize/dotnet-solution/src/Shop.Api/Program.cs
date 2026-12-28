using Shop.Core;

var app = WebApplication.CreateBuilder(args).Build();

app.MapGet("/orders", () => Orders.Open());

app.Run();
