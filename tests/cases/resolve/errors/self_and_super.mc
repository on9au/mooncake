// `self` parameters and uses, `super`, and loop control.

fn helper(self) {}

interface Shape {
    fn area() -> Number;
}

open class Base;

impl Base {
    fn swapped(x: Int, self) {}
    fn make() -> Base { self }
    open fn hello(self) { super.hello(); }
}

class Child(n: Int) : Base() {
    let size: Int = self.n;
}

impl Base for Child {
    fn hello(self) {
        let s = super;
        let f = super.hello;
    }
}

fn outside() {
    print(self);
    break;
    super.x();
}
