// Using classes wrongly: constructing abstract classes, calling abstract methods through
// `super`, and mixing up associated functions and methods.

abstract class Shape(let name: String);

impl Shape {
    abstract fn area(self) -> Number;
    fn describe(self) -> String { self.name }
    fn unit() -> Shape { Circle(1) }
}

class Circle(let r: Number) : Shape("circle") {
    let mut label: String? = nil;
}

impl Shape for Circle {
    fn area(self) -> Number { super.area() }
}

impl Circle {
    fn labelLength(self) -> Int {
        if self.label != nil { self.label.len() } else { 0 }
    }
}

let s = Shape("x");
let c = Circle(2);
print(c.unit());
print(Circle.describe());
c.r = 3;
