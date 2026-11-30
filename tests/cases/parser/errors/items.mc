open fn topLevel() {}
fn noBody();
pub impl Foo {}
final class Done;
open sealed class Both;
class Missing : Base;
class Generic<T>(x: T);
fn generic<T>(x: T) -> T { x }

class Body(pub x: Int) {
    let noInit: Int;
    let noType = 1;
    fn method(self) {}
    init { }
    pub open fn another(self) {}
}

interface Shape {
    fn area(self) -> Number { 0 }
    let side: Int;
    pub fn named(self);
}

impl Shape for Square {
    fn area(self) -> Number;
    abstract fn perimeter(self) -> Number { 4 }
    static fn make() {}
    let x = 1;
}

pub
fn afterStrayModifier() {}

@from class Attributed;
extern fn notHere();
}

fn open() {}
class sealed;
let when = 1;
