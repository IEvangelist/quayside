using Shop.Domain;

namespace Shop.Core;

public static class Orders
{
    public static Order[] Open() => [new Order(1, "Open")];
}
