// The rules for `is`, `when` over sealed classes and `specialize`.

sealed class Shape;
class Circle(let r: Number) : Shape();
class Square(let side: Number) : Shape();
sealed class Curve : Shape();
class Arc(let angle: Number) : Curve();
class Wave(let length: Number) : Curve();

open class Enemy;
class Slime : Enemy();

interface HasArea {
    fn area(self) -> Number;
}

impl HasArea for Circle {
    fn area(self) -> Number { self.r }
}

fn openTest(e: Enemy) -> Int {
    if e is Slime { 3 } else { 1 }
}

fn interfaceTest(a: HasArea) -> Bool {
    a is Circle
}

fn numberTest(n: Number) -> Bool {
    n is Int
}

fn alwaysTrue(s: Shape?, c: Circle) -> Bool {
    s is Shape || c is Circle
}

fn neverTrue(s: Curve) -> Bool {
    s is Circle
}

fn nullableTarget(s: Shape) -> Bool {
    s is Circle?
}

fn missingCase(s: Shape?) -> String {
    when s {
        is Circle => "circle",
        is Arc => "arc",
    }
}

fn missingStatement(s: Shape) {
    when s {
        is Circle => print("circle"),
        is Square => print("square"),
    }
}

fn unreachableArm(s: Shape) -> Int {
    when s {
        is Curve => 1,
        is Circle, is Square => 2,
        is Arc => 3,
    }
}

fn noSubject(s: Shape) -> Int {
    when {
        is Circle => 1,
        else => 2,
    }
}

fn noComment(a: HasArea) -> Number {
    specialize a {
        is Circle => a.r,
        else => a.area(),
    }
}

fn blankLine(a: HasArea) -> Number {
    // FAST PATH: circles are common.

    specialize a {
        is Circle => a.r,
        else => a.area(),
    }
}

fn noReason(a: HasArea) -> Number {
    // FAST PATH:
    specialize a {
        is Circle => a.r,
        else => a.area(),
    }
}

fn notFirst(a: HasArea) -> Number {
    // Circles are common.
    // FAST PATH: skip the call.
    specialize a {
        is Circle => a.r,
        else => a.area(),
    }
}

fn openTarget(s: Shape) -> Int {
    // FAST PATH: curves are common.
    specialize s {
        is Curve => 1,
        else => 2,
    }
}

fn unrelatedTarget(a: HasArea) -> Int {
    // FAST PATH: squares are common.
    // The reason continues on this line.
    specialize a {
        is Square => 1,
        else => 2,
    }
}
