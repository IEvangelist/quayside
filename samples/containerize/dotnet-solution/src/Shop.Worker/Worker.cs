namespace Shop.Worker;

public class Worker(ILogger<Worker> logger) : BackgroundService
{
    protected override async Task ExecuteAsync(CancellationToken stoppingToken)
    {
        while (!stoppingToken.IsCancellationRequested)
        {
            logger.LogInformation("{Count} open orders", Shop.Core.Orders.Open().Length);
            await Task.Delay(30_000, stoppingToken);
        }
    }
}
