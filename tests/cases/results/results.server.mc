// Results: making them, `?` with and without conversion, checking them with `when` and `is`,
// and the helpers (§3.9).

sealed class BankError;
class Frozen : BankError();
class Insufficient(let short: Int) : BankError();

sealed class ShopError;
class SoldOut : ShopError();
class Bank(@from let cause: BankError) : ShopError();

class Account(let mut balance: Int, let frozen: Bool);
class Item(let price: Int, let mut stock: Int);

fn withdraw(account: Account, amount: Int) -> Result<Int, BankError> {
    if account.frozen { return Err(Frozen()); }
    if amount > account.balance { return Err(Insufficient(amount - account.balance)); }
    account.balance -= amount;
    Ok(account.balance)
}

// `?` wraps a `BankError` in `Bank`, through its `@from` parameter.
fn buy(account: Account, item: Item) -> Result<Unit, ShopError> {
    if item.stock == 0 { return Err(SoldOut()); }
    withdraw(account, item.price)?;
    item.stock -= 1;
    Ok()
}

fn describe(account: Account, item: Item) -> String {
    let r = buy(account, item);
    when r {
        is Ok => "bought",
        is Err => when r.error {
            is SoldOut => "sold out",
            is Bank => when r.error.cause {
                is Frozen => "frozen",
                is Insufficient => "short by ${r.error.cause.short}",
            },
        },
    }
}

// A result passed on whole, and one whose error is passed on unchanged.
fn withdrawTwice(account: Account, amount: Int) -> Result<Int, BankError> {
    withdraw(account, amount)?;
    withdraw(account, amount)
}

// `?` on a nullable value returns `nil`.
fn firstWord(text: String) -> String? {
    let at = text.find(" ")?;
    text.sub(0, at)
}

let rich = Account(100, false);
let item = Item(10, 1);
print(describe(rich, item), describe(rich, item));
print(describe(Account(5, false), Item(10, 3)), describe(Account(50, true), Item(1, 1)));
// expect-output: bought	sold out
// expect-output: short by 5	frozen

print(firstWord("hello world") ?: "none", firstWord("hello") ?: "none");
// expect-output: hello	none

let w = withdraw(rich, 1);
if w is Ok {
    print(w.value);
}
// expect-output: 89

// After an early exit on `Err`, the local is `Ok`.
fn balanceAfter(account: Account, amount: Int) -> Int {
    let r = withdraw(account, amount);
    if r is Err {
        return -1;
    }
    r.value
}
print(balanceAfter(rich, 9), balanceAfter(rich, 500));
// expect-output: 80	-1

print(withdraw(rich, 1000).unwrapOr(-1), withdraw(rich, 1).ok() ?: -1, withdraw(rich, 1) ?: 0);
// expect-output: -1	79	78
print(withdraw(rich, 1).expect("rich enough"), withdraw(rich, 1)!!);
// expect-output: 77	76

let twice = withdrawTwice(Account(15, false), 10);
when twice {
    is Ok => print("twice", twice.value),
    else => print("only once"),
}
// expect-output: only once

// A `let mut` result can be reassigned, from a chain too.
let mut attempt = withdraw(Account(3, false), 5);
if attempt is Err {
    attempt = if rich.balance > 50 { withdraw(rich, 5) } else { Err(Frozen()) };
}
print(attempt.unwrapOr(0));
// expect-output: 71

// `let _ =` discards a result on purpose.
let _ = withdraw(rich, 1);
print(rich.balance);
// expect-output: 70
