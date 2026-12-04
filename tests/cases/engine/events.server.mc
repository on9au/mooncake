// Engine events are `Signal<…>` values: `Connect` and `Once` take a listener, which may wait,
// and `Wait` waits for the next firing.

fn onRemoving(descendant: Instance) {
    print("removing ${descendant.Name}");
}

let part = Part();
part.Anchored = true;
part.Parent = workspace;

let touches = part.Touched.Connect(|hit| {
    print("touched by ${hit.Name}");
    await task.wait(1);
});
part.Touched.Once(|hit| print(hit.Name));
workspace.DescendantRemoving.Connect(onRemoving);

Players.PlayerAdded.Connect(|player| {
    // A connection made in a listener needs an owner (§3.14); `let _ =` keeps this one for good.
    let _ = player.CharacterAdded.Connect(|character| {
        print("${player.Name} spawned as ${character.Name}");
    });
});

let mut elapsed = 0.0;
RunService.Heartbeat.Connect(|dt| {
    elapsed += dt;
    if elapsed > 10 && touches.Connected {
        touches.Disconnect();
    }
});

let humanoid = Humanoid();
humanoid.StateChanged.Connect(|old, new| print(old, new));
task.delay(5, || print("five seconds"));

// Listeners stored for later.
let listener: fn(BasePart) yields = |hit| print(hit.Name);
part.TouchEnded.Connect(listener);

let hit = await part.Touched.Wait();
print(hit.Name);
await part.Destroying.Wait();
