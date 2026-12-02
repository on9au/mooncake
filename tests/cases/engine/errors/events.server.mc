// Mistakes with engine events and callbacks.

let part = Part();
let humanoid = Humanoid();

// `Wait` on an event that passes several values.
let change = await humanoid.StateChanged.Wait();
// `Wait` yields.
let hit = part.Touched.Wait();
// The listener takes the event's values.
part.Touched.Connect(|a, b| print(a, b));
part.Touched.Connect(|hit: Player| print(hit.Name));
// A render-step callback can't wait.
RunService.BindToRenderStep("camera", 1, |dt| {
    await task.wait(dt);
});
// An event's methods aren't values.
let signal = part.Touched;
let call = signal.Connect;
