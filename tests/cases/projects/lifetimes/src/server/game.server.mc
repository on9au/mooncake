// Scopes with the engine: connections, instances and `until`.

on Players.PlayerAdded |player| {
    scope(until: player) {
        on player.CharacterAdded |character| {
            scope(until: character) {
                on RunService.Heartbeat |dt| {
                    print("${character.Name} ticks ${dt}");
                }
            }
        }
        defer {
            print("${player.Name} left");
        }
    }
}

scoped(until: part) class Turret(let part: Part) {
    let beam: Beam = own Beam();
    init {
        self.beam.Parent = part;
        let aim = own RunService.Heartbeat.Connect(|dt| self.aim(dt));
        on part.Touched |hit| {
            print(hit.Name);
            if hit.Name == "stop" {
                aim.Disconnect();
            }
        }
    }
}

impl Turret {
    fn aim(self, dt: Number) {
        print(dt);
    }
}

fn spawnTurret(part: Part) -> Turret {
    Turret(part)
}

let round = Scope.until(workspace);
let marker = round.add(Part());
marker.Name = "marker";
let turret = round.add(spawnTurret(Part()));
print(turret.part.Name);
