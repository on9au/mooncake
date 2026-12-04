// Resources need owners, and `own`, `on` and `defer` need a scope (§3.14).

class Timer;

impl Destroyable for Timer {
    fn destroy(self) {
        print("stopped");
    }
}

fn make() -> Timer {
    Timer()
}

fn dropped(part: Part) {
    Timer();
    make();
    part.Touched.Connect(|hit| print(hit.Name));
    let unread = Timer();
    scope {
        let owned = own Timer();
    }
    let _ = Timer();
    let kept = Timer();
    print(kept);
}

fn noScope() {
    own Timer();
    defer {
        print("never");
    }
}

fn notOwnable(maybe: Timer?) {
    scope {
        own 5;
        own maybe;
        own Timer();
    }
}

fn lambdaInBlock(xs: Array<Int>) {
    scope {
        xs.forEach(|x| {
            own Timer();
        });
    }
}

fn notAnEvent(part: Part) {
    scope(until: part) {
        on part.Name {
            print("renamed");
        }
        on part.Touched |a, b| {
            print(a);
        }
    }
}

fn untilNotInstance() {
    scope(until: 5) {
        print("no");
    }
}

fn scopes() {
    let s = Scope();
    s.add(5);
    let t = Scope.until(workspace);
    t.add(Timer());
    t.add(|| print("done"));
    s.destroy();
    Scope.later();
}

// A script's top level is exempt, and may connect with `on`, but not `own` or `defer`.
Timer();
on Players.PlayerAdded |player| {
    on player.Chatted |message, recipient| {
        print(message);
    }
}
own Timer();
