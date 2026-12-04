// Resources, scopes and scoped classes (§3.14), without the engine.

/// A resource written by hand: it says when it's cleaned up.
pub class Timer(pub let name: String);

impl Destroyable for Timer {
    fn destroy(self) {
        print("${self.name} stopped");
    }
}

/// An object with its own scope: what it owns goes when it does.
pub open scoped class Round(let label: String) {
    let clock: Timer = own Timer("${label} clock");
    init {
        defer {
            print("${self.label} over");
        }
    }
}

impl Round {
    pub fn add(self, name: String) -> Timer {
        own Timer(name)
    }
}

/// A subclass shares its base's scope.
pub scoped class Final(label: String) : Round(label) {
    init {
        own Timer("${label} bonus");
    }
}

/// Returns the first even number, leaving a scope block on the way.
pub fn firstEven(xs: Array<Int>) -> Int? {
    for x in xs {
        scope {
            own Timer("check ${x}");
            if x < 0 {
                break;
            }
            if x % 2 == 1 {
                continue;
            }
            return x;
        }
    }
    nil
}

pub sealed class LoadError;
pub class Missing(pub let name: String) : LoadError();

fn load(name: String) -> Result<Int, LoadError> {
    if name.len() > 3 {
        return Err(Missing(name));
    }
    Ok(name.len())
}

/// `?` inside a scope block cleans up before passing the error on.
pub fn total(a: String, b: String) -> Result<Int, LoadError> {
    scope {
        own Timer("loading");
        let x = load(a)?;
        let y = load(b)?;
        return Ok(x + y);
    }
}

/// Scopes nest, and cleanup runs innermost first.
pub fn nested() -> String {
    scope {
        own Timer("outer");
        scope {
            own Timer("inner");
            defer {
                print("inner deferred");
            }
            return "left both";
        }
    }
}

/// A panic leaves the block after its cleanup.
pub fn failing() {
    scope {
        own Timer("doomed");
        panic("boom");
    }
}

/// A scope as a value.
pub fn session() -> Scope {
    let s = Scope();
    s.add(Timer("session"));
    s.add(|| print("session closed"));
    s
}

/// Cleans up anything `Destroyable`.
pub fn finish(item: Destroyable) {
    item.destroy();
}

/// A check before a scope block still narrows inside it and after it.
pub fn narrowed(x: Int?) -> Int {
    if x == nil {
        return 0;
    }
    scope {
        own Timer("narrowed");
        print(x + 1);
    }
    x * 2
}
