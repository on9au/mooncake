// Scopes, `on`, `own`, `defer` and scoped classes (§3.14).

fn blocks(part: Part, xs: Array<Int>) {
    scope {
        let beam = own Beam();
        on part.Touched |hit| {
            print(hit.Name);
        }
        on part.Destroying {
            print("gone");
        }
        on RunService.Heartbeat |dt: Number| { tick(dt); };
        defer {
            print("cleaned up");
        }
    }
    scope(until: part) {
        own await loadTool(part)?;
    };
    for x in xs {
        scope {
            if x > 1 {
                break;
            }
        }
    }
}

scoped class Plain {}

pub scoped(until: part) class Turret(part: Part) : Base(part) {
    let beam: Beam = own Beam();
    init {
        own Tracker(part);
        let aim = own RunService.Heartbeat.Connect(|dt| self.aim(dt));
    }
}

pub open scoped class Round {}
