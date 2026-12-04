// Mistakes with results: each should give one clear error.

sealed class LoadError;
class Missing : LoadError();
class Corrupt(let reason: String) : LoadError();

sealed class SaveError;
class Throttled : SaveError();

class Profile(let coins: Int);

fn load() -> Result<Profile, LoadError> {
    Err(Missing())
}

fn save() -> Result<Unit, SaveError> {
    Ok()
}

// E0328: results can't be stored or passed.
class Slot(let saved: Result<Int, LoadError>);
fn takes(r: Result<Int, LoadError>) {}
fn many() -> Array<Result<Int, LoadError>> {
    []
}
fn maybe() -> Result<Int, LoadError>? {
    nil
}
fn nested() -> Result<Result<Int, LoadError>, LoadError> {
    Err(Missing())
}
fn passed() {
    print(load());
}

// E0329: a result that's thrown away.
fn dropped() {
    save();
}
fn droppedByLambda(xs: Array<Int>) {
    xs.forEach(|x| save());
}

// E0330: `?` with nowhere to go.
fn notAResult() -> Int {
    load()?.coins
}
fn notAResultEither() -> Int {
    let profile = load()?;
    profile.coins
}
fn notNullable(text: String) -> Int {
    text.find("x")?
}
fn wrongError() -> Result<Unit, SaveError> {
    load()?;
    Ok()
}
fn cannotFail() -> Int? {
    5?
}
fn inLambda() {
    let f = |x: Int| load()?;
}

// E0331: the error type must be a sealed class.
fn stringly() -> Result<Int, String> {
    Ok(1)
}
fn intError() {
    let r = Err(5);
}

// E0332: reading a case before checking for it.
fn unchecked() -> Int {
    let r = load();
    r.value.coins
}
fn uncheckedError() {
    let r = load();
    print(r.error);
}

// E0513: `@from` on a class that can't convert.
sealed class ShopError;
class Bank(@from let cause: LoadError, let retries: Int) : ShopError();
class Plain(@from let cause: LoadError);

// A `when` over a result must cover both cases.
fn halfChecked() {
    let r = load();
    when r {
        is Ok => print(r.value.coins),
    }
}

// Results are tested with `is Ok` and `is Err` only.
fn wrongTest() {
    let r = load();
    if r is Profile {
        print("profile");
    }
}

// `Ok` and `Err` aren't types.
fn okType() {
    let r: Ok = load();
}

// An `Unknown` is tested for built-in types only.
fn unknownTest(v: Unknown) {
    if v is Profile {
        print("profile");
    }
}

// Members of the value need `?.`.
fn needsMap() {
    let name = load().coins;
    let upper = load()?.coins.abs();
}

// A result without a value has nothing to map or get.
fn unitMap() {
    let r = save()?.abs();
    let v = save().ok();
}
