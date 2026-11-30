pub sealed class ShopError;
pub class SoldOut : ShopError();
pub class Bank(@from pub let cause: BankError) : ShopError();

fn buy(account: Account, item: Item) -> Result<Unit, ShopError> {
    if item.stock == 0 { return Err(SoldOut()); }
    withdraw(account, item.price)?;
    item.stock -= 1;
    Ok()
}

fn tryBuy(account: Account, item: Item) {
    let r = buy(account, item);
    when r {
        is Ok => print("bought!"),
        is Err => when r.error {
            is SoldOut => print("sold out"),
            is Bank => print("the bank said no"),
        },
    }
    let _ = buy(account, item);
}
