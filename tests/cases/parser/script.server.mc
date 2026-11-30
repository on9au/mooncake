fn makeCrate(at: Vector3) -> Part {
    let crate = Part();
    crate.Name = "Crate";
    crate.Size = Vector3(4, 4, 4);
    crate.Position = at;
    crate.Material = Enum.Material.WoodPlanks;
    crate.Parent = workspace;
    crate
}

for i in 0..5 {
    makeCrate(Vector3(i * 6, 20, 0));
}

let spawns = workspace.FindFirstChild("Spawns") ?: panic("map has no Spawns folder");
for part in spawns.childrenOf::<BasePart>() {
    part.Transparency = 1;
    part.CanCollide = false;
}

for player in Players.GetPlayers() {
    let character = player.Character ?: continue;
    print("${player.Name} has ${character.GetChildren().len()} parts");
}
