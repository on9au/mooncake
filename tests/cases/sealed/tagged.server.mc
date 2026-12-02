// A sealed hierarchy of sealed and final classes without interfaces: objects are tagged tables,
// `when` tests tags, and calls of overridable methods go through a closed-world switch.

pub sealed class Shape(pub let name: String) {
    pub let mut hits: Int = 0;
    init {
        self.hits = self.hits + 1;
    }
}

impl Shape {
    pub abstract fn area(self) -> Number;
    pub open fn describe(self) -> String { "${self.name} with area ${self.area()}" }
    pub fn hit(self) { self.hits += 1; }
}

pub class Circle(pub let r: Number) : Shape("circle");

impl Shape for Circle {
    fn area(self) -> Number { 3 * self.r * self.r }
    fn describe(self) -> String { "round ${super.describe()}" }
}

pub sealed class Polygon(name: String, pub let sides: Int) : Shape(name);

impl Polygon {
    pub fn corners(self) -> Int { self.sides }
}

pub class Square(pub let side: Number) : Polygon("square", 4);

impl Shape for Square {
    fn area(self) -> Number { self.side * self.side }
}

pub class Tri(pub let base: Number, pub let height: Number) : Polygon("tri", 3);

impl Shape for Tri {
    fn area(self) -> Number { self.base * self.height / 2 }
}

fn label(s: Shape?) -> String {
    when s {
        nil => "nothing",
        is Circle => "circle r=${s.r}",
        is Square => "square ${s.side}",
        is Tri => "tri ${s.base}x${s.height}, area ${s.area()}",
    }
}

fn kind(s: Shape) -> String {
    when s {
        is Polygon => "polygon with ${s.corners()} corners",
        is Circle => "circle",
    }
}

fn radius(s: Shape) -> Number {
    if s !is Circle {
        return 0;
    }
    s.r
}

fn isRound(s: Shape?) -> Bool {
    s is Circle
}

fn sides(s: Shape?) -> Int {
    if s is Polygon { s.sides } else { 0 }
}

let shapes: Array<Shape> = [Circle(1), Square(2), Tri(3, 4)];
for s in shapes {
    s.hit();
    print(label(s), kind(s), s.describe(), s.hits);
}
print(label(nil), radius(Circle(5)), radius(Square(1)), isRound(nil), isRound(Circle(1)));
print(sides(Tri(1, 1)), sides(nil), sides(Circle(2)));

// expect-output: circle r=1	circle	round circle with area 3	2
// expect-output: square 2	polygon with 4 corners	square with area 4	2
// expect-output: tri 3x4, area 6	polygon with 3 corners	tri with area 6	2
// expect-output: nothing	5	0	false	true
// expect-output: 3	0	0
