// A module exports its `pub` classes and their types; private ones get a plain `type`.

pub interface Shape {
    fn area(self) -> Number;
}

pub class Square(pub let side: Number);

impl Shape for Square {
    fn area(self) -> Number { self.side * self.side }
}

class Helper(let factor: Number);

impl Helper {
    fn scale(self, n: Number) -> Number { n * self.factor }
}

pub fn doubleArea(s: Shape) -> Number {
    Helper(2).scale(s.area())
}
