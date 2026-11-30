pub sealed class Command;
pub class MoveTo(pub let goal: Vector3) : Command();
pub class Wait(pub let seconds: Number) : Command();

fn describe(cmd: Command?) -> String {
    when cmd {
        nil => "no orders",
        is MoveTo => "moving to ${cmd.goal}",
        is Wait, !is Command => { "waiting" }
        else => "other"
    }
}

fn values(x: Int) -> Int {
    when x {
        0, 1 => x,
        2 => { x * 2 },
    }
}

fn totalArea(shapes: Array<HasArea>) -> Number {
    let mut sum: Number = 0;
    for s in shapes {
        // FAST PATH: most shapes are circles; this inlines their area and skips the dynamic call.
        sum += specialize s {
            is Circle => math.pi * s.r * s.r,
            else => s.area(),
        };
    }
    sum
}

fn loot(e: Enemy) -> Int {
    if e is Slime { 3 } else if e !is Boss? { 2 } else { 1 }
}
