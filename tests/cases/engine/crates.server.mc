// The engine tour of DESIGN.md: creating parts, services, data types, enums and typed lookups.

fn makeCrate(at: Vector3) -> Part {
    let crate = Part();
    crate.Name = "Crate";
    crate.Size = Vector3(4, 4, 4);
    crate.Position = at + Vector3.yAxis * 2;
    crate.Material = Enum.Material.WoodPlanks;
    crate.Color = Color3.fromRGB(160, 110, 60);
    crate.Parent = workspace;
    crate
}

fn shine(part: BasePart) -> String {
    when part.Material {
        Enum.Material.Neon => "glowing",
        Enum.Material.Glass => "clear",
        else => "dull",
    }
}

for i in 0..5 {
    makeCrate(Vector3(i * 6, 20, 0));
}

let spawns = workspace.FindFirstChild("Spawns") ?: panic("map has no Spawns folder");
for part in spawns.childrenOf::<BasePart>() {
    part.Transparency = 1;
    part.CanCollide = false;
    print(shine(part));
}

let pads = spawns.descendantsOf::<Part>();
print(pads.len(), -Vector3.one, CFrame(1, 2, 3).Position);

for player in Players.GetPlayers() {
    let character = player.Character ?: continue;
    print("${player.Name} has ${character.GetChildren().len()} parts");
    let hat = character.findChild::<BasePart>("Hat");
    if hat != nil {
        hat.Anchored = true;
    }
    let root = character.firstChildOf::<Part>();
    print(root?.Name ?: "no root");
}
