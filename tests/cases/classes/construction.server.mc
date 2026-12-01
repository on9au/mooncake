// Two-phase construction: every superclass argument and field is computed, base first, before
// any `init` block runs, so a base `init` can call an override that reads a derived field.

fn trace(label: String, value: Int) -> Int {
    print("eval ${label}");
    value
}

pub open class Tower(pub let range: Number) {
    let rangeSq: Number = range * range;
    let mut target: String? = nil;
    init { self.announce(); }
}

impl Tower {
    open fn announce(self) { print("tower, range ${self.range}, squared ${self.rangeSq}"); }
}

pub class FrostTower(range: Number, pub let slow: Number) : Tower(range) {
    init { print("frost tower ready"); }
}

impl Tower for FrostTower {
    fn announce(self) { print("frost tower, slow ${self.slow}"); }
}

abstract class Base(a: Int) {
    let first: Int = trace("base field", a);
    init { print("base init"); }
}

open class Middle(a: Int, b: Int) : Base(trace("base arg", a + b)) {
    let second: Int = trace("middle field", b);
    init {
        print("middle init one");
    }
    init {
        let note = "two";
        print("middle init ${note}");
    }
}

class Leaf(c: Int) : Middle(trace("middle arg a", c), trace("middle arg b", c * 2)) {
    let third: Int = {
        let doubled = c * 2;
        trace("leaf field", doubled)
    };
    init { print("leaf init ${self.first + self.second + self.third}"); }
}

let tower = FrostTower(4, 0.5);
let plain = Tower(2);
let leaf = Leaf(1);
print(tower.range, plain.range, leaf.third);

// expect-output: frost tower, slow 0.5
// expect-output: frost tower ready
// expect-output: tower, range 2, squared 4
// expect-output: eval middle arg a
// expect-output: eval middle arg b
// expect-output: eval base arg
// expect-output: eval base field
// expect-output: eval middle field
// expect-output: eval leaf field
// expect-output: base init
// expect-output: middle init one
// expect-output: middle init two
// expect-output: leaf init 7
// expect-output: 4	2	2
