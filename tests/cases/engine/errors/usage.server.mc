// Misusing engine APIs: hidden and deprecated members, construction, typed lookups, type tests,
// exhaustiveness, read-only properties and nil.

fn hidden(inst: Instance) -> Bool {
    let players = game.GetService("Players");
    inst.IsA("Part")
}

fn deprecated(inst: Instance) {
    inst.Remove();
}

fn construction() {
    let p = Player();
    let s = Players();
    let v = Vector3(1, 2);
}

fn lookups(inst: Instance) {
    let a = inst.findChild::<String>("x");
    let b = inst.findChild("x");
    let c = inst.GetChildren::<Part>();
}

fn tests(inst: Instance) -> Bool {
    inst is String
}

fn material(part: BasePart) -> Int {
    when part.Material {
        Enum.Material.Neon => 1,
        Enum.Material.Plastic => 2,
    }
}

fn kinds(inst: Instance) {
    when inst {
        is Part => print("part"),
        is Model => print("model"),
    }
}

fn readOnly(inst: Instance) {
    inst.ClassName = "Part";
    let name = workspace.FindFirstChild("x").Name;
}

// LocalPlayer exists only on the client.
let me = Players.LocalPlayer;
