// Client code: the local player, waiting with `await`, and the `yields` effect.

fn waitForRoot(model: Model) -> BasePart {
    await model.waitForChild::<BasePart>("HumanoidRootPart")
}

pub fn settle(seconds: Number) yields -> Number {
    await task.wait(seconds)
}

fn describe(inst: Instance?) -> String {
    when inst {
        nil => "nothing",
        is Part => "a part named ${inst.Name}",
        is Model => "a model with ${inst.GetChildren().len()} children",
        else => "something else",
    }
}

let me = Players.LocalPlayer;
print(me.Name, me.UserId);
let character = me.Character;
if character != nil {
    let root = await waitForRoot(character);
    root.Anchored = false;
    print(describe(root), await settle(0.5));
}
let hat = workspace.FindFirstChild("Hat");
if hat is BasePart {
    hat.Transparency = 0.5;
}
print(describe(hat));
await task.wait();

// `await f()!!` waits for the call, then checks its result.
fn findHat(model: Model) yields -> BasePart? {
    await task.wait();
    model.findChild::<BasePart>("Hat")
}

if character != nil {
    let hatPart = await findHat(character)!!;
    hatPart.Transparency = 1;
}
