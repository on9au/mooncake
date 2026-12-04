import shared.inventory.{Bag, TakeError, NotHeld, Locked, takeBoth};

sealed class QuestError;
class Failed(@from let cause: TakeError) : QuestError();

fn quest(bag: Bag) -> Result<String, QuestError> {
    let loot = takeBoth(bag, "key", "map")?;
    Ok("quest done with ${loot}")
}

fn report(bag: Bag) -> String {
    let r = quest(bag);
    when r {
        is Ok => r.value,
        is Err => when r.error {
            is Failed => when r.error.cause {
                is NotHeld => "missing ${r.error.cause.item}",
                is Locked => "the bag is locked",
            },
        },
    }
}

print(report(Bag(["key", "map", "rope"], false)));
print(report(Bag(["key"], false)));
print(report(Bag([], true)));
// expect-output: quest done with key and map
// expect-output: missing map
// expect-output: the bag is locked
