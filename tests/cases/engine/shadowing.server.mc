// A file's own items shadow engine names, and `Roblox.` still reaches the engine's.

class Part(pub let label: String);

fn workspace() -> String {
    "my workspace"
}

fn tag(part: Part, engine: Roblox.Part) -> String {
    "${part.label} on ${engine.Name}"
}

let mine = Part("crate");
let real = Roblox.Part();
real.Name = "Crate";
real.Size = Roblox.Vector3(4, 4, 4);
real.Material = Roblox.Enum.Material.Neon;
real.Parent = Roblox.workspace;
print(tag(mine, real), workspace(), Vector3.one, Enum.Material.Glass);
