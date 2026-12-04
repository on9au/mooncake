// Engine members that fail in normal operation return results (§3.9).

import mooncake.datastore.{DataStoreError, Throttled};
import shared.errors.{describe, status};

class Profile(let mut coins: Int);

fn decode(saved: Unknown) -> Profile {
    if saved is Map<String, Unknown> {
        let coins = saved["coins"];
        if coins is Int {
            return Profile(coins);
        }
    }
    Profile(0)
}

fn load(store: DataStore, key: String) yields -> Result<Profile, DataStoreError> {
    let saved = await store.GetAsync(key)?;
    Ok(decode(saved))
}

fn save(store: DataStore, key: String, profile: Profile) yields -> Result<Unit, DataStoreError> {
    let fields: MutMap<String, Unknown> = MutMap();
    fields["coins"] = profile.coins;
    await store.SetAsync(key, fields)?;
    Ok()
}

fn addCoins(store: DataStore, key: String, amount: Int) yields -> Result<Int, DataStoreError> {
    await store.UpdateAsync(key, |old| {
        let profile = decode(old);
        let fields: MutMap<String, Unknown> = MutMap();
        fields["coins"] = profile.coins + amount;
        fields
    })?;
    await store.IncrementAsync("total", amount)
}

fn userName(id: User) yields -> String {
    await Players.GetNameFromUserIdAsync(id) ?: "someone"
}

fn onJoin(store: DataStore, player: Player) yields {
    let r = await load(store, "player_${player.UserId}");
    when r {
        is Ok => print("${player.Name} has ${r.value.coins} coins"),
        is Err => when r.error {
            is Throttled => print("try again soon"),
            else => print(describe(r.error)),
        },
    }
}

print(describe(DataStoreError.fromMessage("301: GetAsync request dropped.")));
print(describe(DataStoreError.fromMessage("104: Cannot store Array in data store.")));
print(describe(DataStoreError.fromMessage("502: API Services rejected request.")));
print(describe(DataStoreError.fromMessage("Studio access to APIs is not allowed.")));
print(status("HTTP 429 (Too Many Requests)"), status("Http requests are not enabled."), status("Timedout"));
// expect-output: throttled 301
// expect-output: invalid 104
// expect-output: unavailable 502
// expect-output: other: Studio access to APIs is not allowed.
// expect-output: status 429	disabled	other
